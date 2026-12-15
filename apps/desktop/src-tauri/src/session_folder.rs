//! The session folder on disk (PRD §8.2, §8.3), behind the page's `Folder` interface: atomic writes, a
//! `.<name>.lock` file held while checking the version and writing, and versions that are the SHA-256 of the
//! bytes, as in the browser and the CLI.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::files::write_atomic;

/// A lock file older than this belongs to a writer that died.
const STALE_LOCK: Duration = Duration::from_secs(10);
/// How long a write waits for another writer's lock before failing (and being retried by the page).
const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(25);

/// A failed call. `kind` is one the page acts on (`conflict`, `exists`, `missing`, `name`), or None for an
/// ordinary error, which the page shows and tries again.
#[derive(Debug)]
pub struct FolderError {
    pub kind: Option<&'static str>,
    pub message: String,
}

impl FolderError {
    fn new(kind: &'static str, message: String) -> Self {
        Self { kind: Some(kind), message }
    }
}

impl From<io::Error> for FolderError {
    fn from(e: io::Error) -> Self {
        Self { kind: None, message: e.to_string() }
    }
}

type Result<T> = std::result::Result<T, FolderError>;

pub fn version_of(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub struct SessionFolder {
    root: PathBuf,
    /// One write or move at a time from this app; the lock files keep other programs out.
    writing: Mutex<()>,
}

impl SessionFolder {
    pub fn new(root: PathBuf) -> Self {
        Self { root, writing: Mutex::new(()) }
    }

    /// The absolute path for a folder path (`Session.txt`, `.abacite/trash/Session.txt`), refusing any that
    /// leave it.
    fn resolve(&self, relative: &str) -> Result<PathBuf> {
        let bad = |p: &str| {
            p.is_empty()
                || p == "."
                || p == ".."
                || p.contains(['\\', '\0'])
                || (cfg!(windows) && p.contains(':'))
        };
        if relative.split('/').any(bad) {
            return Err(FolderError::new("name", format!("“{relative}” isn’t a file name in the folder.")));
        }
        Ok(relative.split('/').fold(self.root.clone(), |path, part| path.join(part)))
    }

    fn list(&self, dir: &str) -> Result<Vec<String>> {
        let full = if dir.is_empty() { self.root.clone() } else { self.resolve(dir)? };
        let entries = match fs::read_dir(full) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            other => other?,
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        Ok(names)
    }

    /// The file's text and version, or None when it isn't there.
    fn read(&self, relative: &str) -> Result<Option<(String, String)>> {
        match fs::read(self.resolve(relative)?) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
            Ok(bytes) => Ok(Some((String::from_utf8_lossy(&bytes).into_owned(), version_of(&bytes)))),
        }
    }

    /// Writes `text` when the file is still at `expected` (None: when there is no file). Returns the new version.
    fn write(&self, relative: &str, text: &str, expected: Option<&str>) -> Result<String> {
        let file = self.resolve(relative)?;
        self.locked(&file, || {
            let now = self.read(relative)?.map(|(_, version)| version);
            if now.as_deref() != expected {
                return Err(FolderError::new("conflict", format!("“{relative}” changed somewhere else.")));
            }
            write_atomic(&file, text.as_bytes())?;
            Ok(version_of(text.as_bytes()))
        })
    }

    /// Moves a file to a free name, making its folder. Never replaces a file.
    fn rename(&self, from: &str, to: &str) -> Result<()> {
        let (a, b) = (self.resolve(from)?, self.resolve(to)?);
        let missing = || FolderError::new("missing", format!("“{from}” isn’t there any more."));
        let taken = || FolderError::new("exists", format!("“{to}” is taken."));
        self.locked(&a, || {
            if let Some(folder) = b.parent() {
                fs::create_dir_all(folder)?;
            }
            // A hard link fails if the name is taken, so nothing is ever replaced, even by a race.
            match fs::hard_link(&a, &b) {
                Ok(()) => Ok(fs::remove_file(&a)?),
                Err(e) if e.kind() == ErrorKind::NotFound => Err(missing()),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(taken()),
                // A file system without hard links (FAT, some network drives): check, then rename.
                Err(_) if !a.try_exists()? => Err(missing()),
                Err(_) if b.try_exists()? => Err(taken()),
                Err(_) => Ok(fs::rename(&a, &b)?),
            }
        })
    }

    /// Runs `task` holding `.<name>.lock` beside `file`, so the CLI or a second copy can't write in between.
    fn locked<T>(&self, file: &Path, task: impl FnOnce() -> Result<T>) -> Result<T> {
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
            return Err(io::Error::from(ErrorKind::InvalidInput).into());
        };
        fs::create_dir_all(folder)?;
        let lock = LockFile::take(folder.join(format!(".{}.lock", name.to_string_lossy())))?;
        let result = task();
        drop(lock);
        result
    }

    /// Waits for a write that is under way, so quitting doesn't cut it off.
    pub fn finish_writing(&self) {
        drop(self.writing.lock());
    }

    /// One call from the page: `list`, `read`, `write` or `move`, with its arguments.
    fn run(&self, op: &str, args: &[Value]) -> Result<Value> {
        let text = |i: usize| {
            args.get(i)
                .and_then(Value::as_str)
                .ok_or_else(|| FolderError::new("name", "A file name is missing.".into()))
        };
        match op {
            "list" => Ok(json!(self.list(args.first().and_then(Value::as_str).unwrap_or(""))?)),
            "read" => Ok(match self.read(text(0)?)? {
                Some((text, version)) => json!({ "text": text, "version": version }),
                None => Value::Null,
            }),
            "write" => {
                let expected = if args.get(2).is_some_and(Value::is_null) { None } else { Some(text(2)?) };
                Ok(json!(self.write(text(0)?, text(1)?, expected)?))
            }
            "move" => self.rename(text(0)?, text(1)?).map(|()| Value::Null),
            _ => Err(FolderError { kind: None, message: format!("Unknown folder call {op}.") }),
        }
    }
}

/// Answers a folder call. Errors are values, so the page gets their kind.
pub fn folder_call(folder: Option<&SessionFolder>, op: &str, args: &[Value]) -> Value {
    let result = match folder {
        Some(folder) => folder.run(op, args),
        None => Err(FolderError { kind: None, message: "No session folder is open.".into() }),
    };
    match result {
        Ok(value) => json!({ "ok": true, "value": value }),
        Err(e) => json!({ "ok": false, "kind": e.kind, "message": e.message }),
    }
}

/// A lock file, removed when dropped.
struct LockFile(PathBuf);

impl LockFile {
    fn take(path: PathBuf) -> Result<Self> {
        let deadline = Instant::now() + LOCK_WAIT;
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut handle) => {
                    let lock = Self(path);
                    handle.write_all(std::process::id().to_string().as_bytes())?;
                    return Ok(lock);
                }
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
                Err(_) => {}
            }
            let age = fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if age.is_some_and(|age| age > STALE_LOCK) {
                let _ = fs::remove_file(&path);
            } else if Instant::now() > deadline {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                return Err(FolderError {
                    kind: None,
                    message: format!("{name} is held by another writer."),
                });
            } else {
                sleep(LOCK_POLL);
            }
        }
    }
}

impl Drop for LockFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_dir;

    fn kind(reply: &Value) -> Option<&str> {
        reply["kind"].as_str()
    }

    #[test]
    fn writes_read_back_with_the_sha_256_of_their_bytes() {
        let temp = temp_dir();
        let folder = SessionFolder::new(temp.path().join("Abacite"));
        let call = |op: &str, args: Value| folder_call(Some(&folder), op, args.as_array().unwrap());
        assert_eq!(call("list", json!([])), json!({ "ok": true, "value": [] }));
        assert_eq!(call("read", json!(["a.txt"]))["value"], Value::Null);
        let wrote = call("write", json!(["a.txt", "1+2  # = 3\n", null]));
        assert_eq!(wrote["value"], version_of("1+2  # = 3\n".as_bytes()));
        assert_eq!(version_of(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(call("read", json!(["a.txt"]))["value"]["text"], "1+2  # = 3\n");
        // Only the file is left: no lock and no temporary file.
        assert_eq!(call("list", json!([""]))["value"], json!(["a.txt"]));
    }

    #[test]
    fn a_write_against_an_old_version_is_a_conflict() {
        let temp = temp_dir();
        let folder = SessionFolder::new(temp.path().to_path_buf());
        let call = |op: &str, args: Value| folder_call(Some(&folder), op, args.as_array().unwrap());
        call("write", json!(["a.txt", "mine", null]));
        fs::write(temp.path().join("a.txt"), "theirs").unwrap();
        assert_eq!(kind(&call("write", json!(["a.txt", "more", version_of(b"mine")]))), Some("conflict"));
        assert_eq!(kind(&call("write", json!(["a.txt", "more", null]))), Some("conflict"));
        assert_eq!(fs::read_to_string(temp.path().join("a.txt")).unwrap(), "theirs");
    }

    #[test]
    fn a_move_never_replaces_a_file() {
        let temp = temp_dir();
        let folder = SessionFolder::new(temp.path().to_path_buf());
        let call = |op: &str, args: Value| folder_call(Some(&folder), op, args.as_array().unwrap());
        call("write", json!(["a.txt", "a", null]));
        call("write", json!(["b.txt", "b", null]));
        assert_eq!(kind(&call("move", json!(["a.txt", "b.txt"]))), Some("exists"));
        assert_eq!(kind(&call("move", json!(["gone.txt", "c.txt"]))), Some("missing"));
        assert_eq!(call("move", json!(["a.txt", ".abacite/trash/a.txt"]))["ok"], true);
        assert_eq!(fs::read_to_string(temp.path().join(".abacite/trash/a.txt")).unwrap(), "a");
        assert_eq!(call("list", json!([""]))["value"], json!(["b.txt"]));
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        let temp = temp_dir();
        let folder = SessionFolder::new(temp.path().to_path_buf());
        for name in ["../a.txt", "/etc/passwd", "a//b", "", ".", "a\\b", "a\0b"] {
            assert_eq!(kind(&folder_call(Some(&folder), "read", &[json!(name)])), Some("name"), "{name:?}");
        }
        assert_eq!(kind(&folder_call(Some(&folder), "write", &[json!("a.txt")])), Some("name"));
        assert_eq!(folder_call(None, "list", &[])["ok"], false);
        assert_eq!(folder_call(Some(&folder), "chmod", &[])["kind"], Value::Null);
    }

    #[test]
    fn a_held_lock_stops_a_write_and_a_stale_one_is_taken_over() {
        let temp = temp_dir();
        let folder = SessionFolder::new(temp.path().to_path_buf());
        let lock = temp.path().join(".a.txt.lock");
        fs::write(&lock, "1").unwrap();
        let reply = folder_call(Some(&folder), "write", &[json!("a.txt"), json!("x"), Value::Null]);
        assert_eq!(reply["message"], ".a.txt.lock is held by another writer.");
        let old = std::time::SystemTime::now() - STALE_LOCK * 2;
        fs::File::options().write(true).open(&lock).unwrap().set_modified(old).unwrap();
        let reply = folder_call(Some(&folder), "write", &[json!("a.txt"), json!("x"), Value::Null]);
        assert_eq!(reply["ok"], true);
        assert!(!lock.exists());
    }
}
