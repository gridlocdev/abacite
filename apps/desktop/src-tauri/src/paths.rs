//! Where the desktop app keeps its own files (PRD §12).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The start of the name of each headless run's profile folder in the system's temporary folder.
pub const HEADLESS_PREFIX: &str = "abacite-headless-";
/// A profile younger than this may belong to a run that is still going.
const STALE: Duration = Duration::from_secs(60 * 60);

/// The environment variables the app reads, gathered once so tests can pass their own.
pub type Env = HashMap<String, String>;

/// `--headless` or ABACITE_HEADLESS=1, for automated checks: nothing is ever shown on the owner's screen.
pub fn is_headless(args: &[String], env: &Env) -> bool {
    args.iter().any(|a| a == "--headless") || env.get("ABACITE_HEADLESS").is_some_and(|v| v == "1")
}

#[derive(Debug, PartialEq)]
pub struct DataFolder {
    pub folder: PathBuf,
    /// True for a check's own profile: the owner's Documents, iCloud Drive and settings are never used.
    pub overridden: bool,
}

/// The folder for the app's own files. ABACITE_USER_DATA moves it, and a headless run without that gets a
/// fresh one from `make_temp`, so a check never reads the owner's profile. `config` is the system's folder
/// for app settings: `Abacite` inside it is where the Electron versions kept theirs.
pub fn data_folder(
    env: &Env,
    headless: bool,
    config: &Path,
    make_temp: impl FnOnce() -> PathBuf,
) -> DataFolder {
    if let Some(dir) = env.get("ABACITE_USER_DATA").filter(|d| !d.is_empty()) {
        let folder = std::path::absolute(dir).unwrap_or_else(|_| PathBuf::from(dir));
        return DataFolder { folder, overridden: true };
    }
    if headless {
        return DataFolder { folder: make_temp(), overridden: true };
    }
    DataFolder { folder: config.join("Abacite"), overridden: false }
}

/// Where new session folders go by default, and how the UI names it.
#[derive(Debug, PartialEq)]
pub struct DefaultParent {
    pub folder: PathBuf,
    pub label: &'static str,
}

/// The folder that holds the default session folder (PRD §8.2): the root of iCloud Drive on a Mac that has it
/// turned on, otherwise Documents. A check's run always gets its own Documents folder.
pub fn default_parent(
    mac: bool,
    home: &Path,
    documents: &Path,
    data: &DataFolder,
    exists: impl Fn(&Path) -> bool,
) -> DefaultParent {
    if data.overridden {
        return DefaultParent { folder: data.folder.join("Documents"), label: "Documents" };
    }
    let icloud = home.join("Library/Mobile Documents/com~apple~CloudDocs");
    if mac && exists(&icloud) {
        return DefaultParent { folder: icloud, label: "iCloud Drive" };
    }
    DefaultParent { folder: documents.to_path_buf(), label: "Documents" }
}

/// Removes earlier headless runs' profiles from `temp`: folders named for them that are over an hour old.
pub fn remove_stale_profiles(temp: &Path, now: SystemTime) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(temp) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(HEADLESS_PREFIX))
        .filter(|e| {
            e.metadata().is_ok_and(|m| {
                m.is_dir() && m.modified().is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > STALE))
            })
        })
        .map(|e| e.path())
        .filter(|folder| std::fs::remove_dir_all(folder).is_ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn headless_comes_from_the_flag_or_the_variable() {
        assert!(is_headless(&["abacite".into(), "--headless".into()], &env(&[])));
        assert!(is_headless(&[], &env(&[("ABACITE_HEADLESS", "1")])));
        assert!(!is_headless(&["abacite".into()], &env(&[("ABACITE_HEADLESS", "0")])));
    }

    #[test]
    fn a_check_never_uses_the_owners_files() {
        let config = Path::new("/config");
        let temp = || PathBuf::from("/temp/run");
        let own = data_folder(&env(&[]), false, config, temp);
        assert_eq!(own, DataFolder { folder: "/config/Abacite".into(), overridden: false });
        let check = data_folder(&env(&[]), true, config, temp);
        assert_eq!(check, DataFolder { folder: "/temp/run".into(), overridden: true });
        // An absolute path on every system: on Windows "/profile" has no drive and would gain the current one.
        let profile = std::env::temp_dir().join("profile");
        let named =
            data_folder(&env(&[("ABACITE_USER_DATA", profile.to_str().unwrap())]), true, config, temp);
        assert_eq!(named, DataFolder { folder: profile, overridden: true });

        let parent = |data: &DataFolder, mac, cloud: bool| {
            default_parent(mac, Path::new("/home"), Path::new("/home/Documents"), data, |_| cloud)
        };
        assert_eq!(parent(&check, true, true).folder, Path::new("/temp/run/Documents"));
        assert_eq!(parent(&own, true, true).label, "iCloud Drive");
        assert_eq!(parent(&own, true, false).folder, Path::new("/home/Documents"));
        assert_eq!(parent(&own, false, true).label, "Documents");
    }

    #[test]
    fn only_old_headless_profiles_are_removed() {
        let temp = crate::testing::temp_dir();
        let old = temp.path().join("abacite-headless-1");
        std::fs::create_dir(&old).unwrap();
        std::fs::create_dir(temp.path().join("other")).unwrap();
        assert!(remove_stale_profiles(temp.path(), SystemTime::now()).is_empty());
        let later = SystemTime::now() + STALE * 2;
        assert_eq!(remove_stale_profiles(temp.path(), later), [old]);
        assert!(temp.path().join("other").exists());
    }
}
