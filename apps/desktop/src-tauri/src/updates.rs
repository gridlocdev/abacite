//! The update check (PRD §12): on start, at most once a day, ask GitHub for the newest release and tell the page
//! when it is newer than this version. It only reads; nothing is downloaded or installed.

use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

use crate::files::{read_json, write_json};

const RELEASES_API: &str = "https://api.github.com/repos/gridlocdev/abacite/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/gridlocdev/abacite/releases";
/// The check runs at most this often.
const CHECK_INTERVAL_MS: u64 = 24 * 60 * 60 * 1000;
const TIMEOUT: Duration = Duration::from_secs(15);

/// A published release: its version without the `v`, and its page.
#[derive(Debug, PartialEq, Serialize)]
pub struct Release {
    pub version: String,
    pub url: String,
}

/// `v1.2.3` or `1.2.3` → [1, 2, 3]; None for anything else, pre-releases included.
fn parse_version(v: &str) -> Option<[u64; 3]> {
    let v = v.trim();
    let parts: Vec<&str> = v.strip_prefix('v').unwrap_or(v).split('.').collect();
    let number = |s: &str| if s.bytes().all(|b| b.is_ascii_digit()) { s.parse().ok() } else { None };
    match parts[..] {
        [a, b, c] => Some([number(a)?, number(b)?, number(c)?]),
        _ => None,
    }
}

/// True when `latest` is a newer version than `current`; false when either can't be read.
pub fn is_newer(latest: &str, current: &str) -> bool {
    matches!((parse_version(latest), parse_version(current)), (Some(a), Some(b)) if a > b)
}

/// The release in GitHub's `releases/latest` answer. Its link must be on this app's releases page.
pub fn parse_release(json: &Value) -> Option<Release> {
    let tag = json["tag_name"].as_str()?.trim();
    parse_version(tag)?;
    if json["draft"] == true || json["prerelease"] == true {
        return None;
    }
    let page = format!("{RELEASES_PAGE}/");
    let url = json["html_url"].as_str().filter(|u| u.starts_with(&page)).unwrap_or(RELEASES_PAGE);
    Some(Release { version: tag.strip_prefix('v').unwrap_or(tag).into(), url: url.into() })
}

/// Asks GitHub for the newest release.
pub fn fetch_latest_release() -> Result<Release, String> {
    let agent =
        ureq::Agent::new_with_config(ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).build());
    let mut answer = agent
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "Abacite")
        .call()
        .map_err(|e| e.to_string())?;
    let json: Value = answer.body_mut().read_json().map_err(|e| e.to_string())?;
    parse_release(&json).ok_or_else(|| "No release found".into())
}

/// The start-up check: a newer release, or None when there is none or the last check was less than a day ago.
/// The time is saved before asking, so a failing network doesn't ask on every start.
pub fn check_for_update(
    file: &Path,
    current: &str,
    now_ms: u64,
    latest: impl FnOnce() -> Result<Release, String>,
) -> Result<Option<Release>, String> {
    let last = read_json(file).and_then(|v| v["lastCheck"].as_f64()).unwrap_or(0.0) as u64;
    if last <= now_ms && now_ms - last < CHECK_INTERVAL_MS {
        return Ok(None);
    }
    write_json(file, &json!({ "lastCheck": now_ms })).map_err(|e| e.to_string())?;
    let release = latest()?;
    Ok(is_newer(&release.version, current).then_some(release))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str) -> Release {
        Release { version: version.into(), url: RELEASES_PAGE.into() }
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("v1.10.0", "1.9.9"));
        assert!(!is_newer("1.1.0", "1.1.0"));
        assert!(!is_newer("1.0.9", "1.1.0"));
        for odd in ["2.0.0-beta", "2.0", "2.0.0.1", "", "v", "+2.0.0"] {
            assert!(!is_newer(odd, "1.0.0"), "{odd}");
        }
    }

    #[test]
    fn a_release_links_only_to_the_apps_own_page() {
        let page = format!("{RELEASES_PAGE}/tag/v2.0.0");
        let read = |v: Value| parse_release(&v);
        assert_eq!(read(json!({ "tag_name": "v2.0.0", "html_url": page })).unwrap().url, page);
        let odd = read(json!({ "tag_name": "v2.0.0", "html_url": "https://example.com/" })).unwrap();
        assert_eq!(odd, release("2.0.0"));
        assert_eq!(read(json!({ "tag_name": "v2.0.0", "prerelease": true })), None);
        assert_eq!(read(json!({ "tag_name": "v2.0.0", "draft": true })), None);
        assert_eq!(read(json!("nonsense")), None);
    }

    #[test]
    fn asks_once_a_day_even_when_the_network_fails() {
        let temp = crate::testing::temp_dir();
        let file = temp.path().join("updates.json");
        let day = CHECK_INTERVAL_MS;
        let check = |now, answer| check_for_update(&file, "1.1.0", now, || answer);
        assert!(check(5 * day, Err("offline".into())).is_err());
        assert_eq!(check(5 * day + 1, Ok(release("2.0.0"))), Ok(None));
        assert_eq!(check(6 * day, Ok(release("2.0.0"))), Ok(Some(release("2.0.0"))));
        assert_eq!(check(7 * day, Ok(release("1.1.0"))), Ok(None));
        // A clock that was set back doesn't stop the check for good.
        assert_eq!(check(2 * day, Ok(release("2.0.0"))), Ok(Some(release("2.0.0"))));
    }
}
