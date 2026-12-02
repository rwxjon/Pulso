//! Update checks: a newer Pulso release tag on GitHub, and how long the
//! installed Soloist build has left before Spotify's 90-day expiry.
//!
//! Nothing is downloaded or installed here. The terminal only shows notices
//! with the command that updates Pulso or Soloist.

use std::{
    env, fs,
    path::Path,
    process::Stdio,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{config::Config, config::private_json, providers::spotify::SpotifyProvider};

/// Spotify states that each Soloist build expires this many days after its build date.
pub const SOLOIST_LIFETIME_DAYS: i64 = 90;
/// Show the Soloist expiry as a warning from this many days before it.
pub const SOLOIST_WARNING_DAYS: i64 = 14;
const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
const CACHE_FILE: &str = "update-check.json";
/// Set to any value to skip the GitHub release check.
pub const OPT_OUT_ENV: &str = "PULSO_NO_UPDATE_CHECK";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoloistBuild {
    pub version: String,
    /// Negative once the build has expired.
    pub days_left: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    Soloist(SoloistBuild),
    /// A release tag newer than this build, such as "v0.8.0".
    NewVersion(String),
}

/// Runs both checks on a background thread and reports what it finds.
pub fn spawn(config: Config, check_soloist: bool) -> Receiver<Notice> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("pulso-update-check".into())
        .spawn(move || {
            if check_soloist && let Some(build) = soloist_build(&config) {
                let _ = tx.send(Notice::Soloist(build));
            }
            if env::var_os(OPT_OUT_ENV).is_none()
                && let Some(tag) = latest_release(&config.data_dir)
                && is_newer(&tag, env!("CARGO_PKG_VERSION"))
            {
                let _ = tx.send(Notice::NewVersion(tag));
            }
        });
    rx
}

/// Asks the configured Soloist for its version and build date.
pub fn soloist_build(config: &Config) -> Option<SoloistBuild> {
    let provider = SpotifyProvider {
        config: config.clone(),
    };
    let output = provider
        .version_command()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    parse_soloist_version(&String::from_utf8_lossy(&output.stdout), today())
}

/// Parses output such as
/// `soloist 1.4.0.29 build 1796104864 (20261201) (gcedbef4d51) (linux/x86_64)`.
pub fn parse_soloist_version(output: &str, today: i64) -> Option<SoloistBuild> {
    let line = output.lines().next()?;
    let version = line.split_whitespace().nth(1)?.to_owned();
    let date = line
        .split(['(', ')'])
        .find(|part| part.len() == 8 && part.bytes().all(|b| b.is_ascii_digit()))?;
    let year = date[..4].parse().ok()?;
    let month = date[4..6].parse().ok()?;
    let day = date[6..].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let built = days_from_civil(year, month, day);
    Some(SoloistBuild {
        version,
        days_left: built + SOLOIST_LIFETIME_DAYS - today,
    })
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn today() -> i64 {
    (epoch_secs() / 86_400) as i64
}

#[derive(Serialize, Deserialize)]
struct Cache {
    checked_at: u64,
    latest: Option<String>,
}

/// The newest release tag, from a cache refreshed at most once a day.
fn latest_release(data_dir: &Path) -> Option<String> {
    let path = data_dir.join(CACHE_FILE);
    let now = epoch_secs();
    let cached = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Cache>(&bytes).ok());
    if let Some(cache) = &cached
        && now.saturating_sub(cache.checked_at) < CHECK_INTERVAL_SECS
    {
        return cache.latest.clone();
    }
    let latest = fetch_tags().map(|tags| newest_tag(&tags));
    // Remember failures too, so an offline start does not retry on every launch.
    let latest = latest.unwrap_or_else(|| cached.and_then(|cache| cache.latest));
    let _ = private_json(
        &path,
        &Cache {
            checked_at: now,
            latest: latest.clone(),
        },
    );
    latest
}

/// Reads tag names from the repository in Cargo.toml.
fn fetch_tags() -> Option<Vec<String>> {
    let api = tags_url(env!("CARGO_PKG_REPOSITORY"))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    let value: Value = agent
        .get(&api)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "pulso-update-check")
        .call()
        .ok()?
        .body_mut()
        .read_json()
        .ok()?;
    Some(
        value
            .as_array()?
            .iter()
            .filter_map(|tag| tag["name"].as_str().map(str::to_owned))
            .collect(),
    )
}

fn tags_url(repository: &str) -> Option<String> {
    let url = url::Url::parse(repository).ok()?;
    if url.host_str() != Some("github.com") {
        return None;
    }
    let mut parts = url.path_segments()?;
    let owner = parts.next().filter(|s| !s.is_empty())?;
    let repo = parts.next().filter(|s| !s.is_empty())?;
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    Some(format!(
        "https://api.github.com/repos/{owner}/{repo}/tags?per_page=100"
    ))
}

/// Parses "v1.2.3" or "1.2.3". Pre-release and other tags are ignored.
fn semver(tag: &str) -> Option<(u64, u64, u64)> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let version = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(version)
}

fn newest_tag(tags: &[String]) -> Option<String> {
    tags.iter()
        .filter_map(|tag| semver(tag).map(|version| (version, tag)))
        .max_by_key(|(version, _)| *version)
        .map(|(_, tag)| tag.clone())
}

pub fn is_newer(tag: &str, current: &str) -> bool {
    matches!((semver(tag), semver(current)), (Some(tag), Some(current)) if tag > current)
}

/// The command that updates this clone, shown in notices.
pub fn update_command() -> String {
    let repo = env!("CARGO_MANIFEST_DIR");
    let script = if cfg!(windows) {
        r"powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -Update"
    } else {
        "./scripts/install.sh --update"
    };
    if Path::new(repo).join("scripts").is_dir() {
        format!("cd {repo} && {script}")
    } else {
        format!("{script} (in your Pulso clone)")
    }
}

/// The command that downloads the current Soloist build.
pub fn soloist_update_command() -> &'static str {
    if cfg!(windows) {
        r"scripts\install.ps1 -UpdateSoloist"
    } else {
        "./scripts/install.sh --update-soloist"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soloist_build_date_gives_days_until_expiry() {
        let output = "soloist 1.4.0.29 build 1796104864 (20261201) (gcedbef4d51) (linux/x86_64)\n";
        let built = days_from_civil(2026, 12, 1);
        let build = parse_soloist_version(output, built + 10).unwrap();
        assert_eq!(build.version, "1.4.0.29");
        assert_eq!(build.days_left, 80);
        assert_eq!(
            parse_soloist_version(output, built + 95).unwrap().days_left,
            -5
        );
        assert!(parse_soloist_version("soloist 1.4 (no date)", 0).is_none());
        assert!(parse_soloist_version("", 0).is_none());
    }

    #[test]
    fn civil_dates_match_known_epoch_days() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(2026, 12, 2), 20_789);
    }

    #[test]
    fn release_tags_compare_as_versions() {
        let tags = ["v0.7.0", "v0.10.0", "v0.9.1", "nightly", "v1.0.0-rc1"].map(String::from);
        assert_eq!(newest_tag(&tags).as_deref(), Some("v0.10.0"));
        assert!(is_newer("v0.10.0", "0.7.0"));
        assert!(!is_newer("v0.7.0", "0.7.0"));
        assert!(!is_newer("nightly", "0.7.0"));
        assert_eq!(newest_tag(&[]), None);
    }

    #[test]
    fn tags_come_only_from_the_github_repository() {
        assert_eq!(
            tags_url("https://github.com/rwxjon/Pulso").as_deref(),
            Some("https://api.github.com/repos/rwxjon/Pulso/tags?per_page=100")
        );
        assert_eq!(
            tags_url("https://github.com/rwxjon/Pulso.git").as_deref(),
            Some("https://api.github.com/repos/rwxjon/Pulso/tags?per_page=100")
        );
        assert!(tags_url("https://example.com/rwxjon/Pulso").is_none());
        assert!(tags_url("https://github.com/").is_none());
    }

    #[test]
    fn a_recent_check_is_served_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        private_json(
            &dir.path().join(CACHE_FILE),
            &Cache {
                checked_at: epoch_secs(),
                latest: Some("v9.9.9".into()),
            },
        )
        .unwrap();
        assert_eq!(latest_release(dir.path()).as_deref(), Some("v9.9.9"));
    }
}
