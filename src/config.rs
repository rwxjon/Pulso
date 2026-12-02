use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use rand::Rng;
use serde::Serialize;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

use crate::cli::Cli;

#[derive(Clone)]
pub struct Config {
    pub soloist_bin: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl Config {
    pub fn from_cli(cli: &Cli) -> Result<Self> {
        let data_dir = cli
            .data_dir
            .clone()
            .map_or_else(|| default_dir(false), Ok)?;
        let cache_dir = cli
            .cache_dir
            .clone()
            .map_or_else(|| default_dir(true), Ok)?;
        ensure!(
            data_dir.is_absolute(),
            "--data-dir must be an absolute path"
        );
        ensure!(
            cache_dir.is_absolute(),
            "--cache-dir must be an absolute path"
        );
        Ok(Self {
            soloist_bin: resolve_soloist(cli.soloist_bin.clone(), managed_bin_dir().as_deref()),
            data_dir,
            cache_dir,
        })
    }
}

pub const SOLOIST_EXE: &str = if cfg!(windows) {
    "soloist.exe"
} else {
    "soloist"
};

/// Folder where scripts/install places Pulso-managed executables such as Soloist.
/// Keep in sync with scripts/install.sh and scripts/install.ps1 (they ask `pulso paths`).
pub fn managed_bin_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        let base = absolute_env("LOCALAPPDATA")
            .or_else(|| home_dir().map(|home| home.join("AppData/Local")))?;
        return Some(base.join("Pulso").join("bin"));
    }
    if cfg!(target_os = "macos") {
        return Some(home_dir()?.join("Library/Application Support/Pulso/bin"));
    }
    let base =
        absolute_env("XDG_DATA_HOME").or_else(|| home_dir().map(|h| h.join(".local/share")))?;
    Some(base.join("pulso/bin"))
}

/// An explicit path wins, then the managed copy, then a PATH lookup.
fn resolve_soloist(explicit: Option<PathBuf>, managed_dir: Option<&Path>) -> PathBuf {
    explicit
        .or_else(|| {
            managed_dir
                .map(|dir| dir.join(SOLOIST_EXE))
                .filter(|path| path.is_file())
        })
        .unwrap_or_else(|| PathBuf::from(SOLOIST_EXE))
}

pub fn home_dir() -> Option<PathBuf> {
    absolute_env(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
}

fn absolute_env(variable: &str) -> Option<PathBuf> {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn default_dir(cache: bool) -> Result<PathBuf> {
    if cfg!(windows) {
        let base = absolute_env("LOCALAPPDATA")
            .or_else(|| home_dir().map(|home| home.join("AppData/Local")))
            .context("Could not locate Local AppData; set --data-dir and --cache-dir explicitly")?;
        let role = if cache { "cache" } else { "data" };
        return Ok(base.join("Pulso").join(role).join("spotify"));
    }
    if cfg!(target_os = "macos") {
        let home = home_dir().context("Could not locate your home directory")?;
        let base = if cache {
            "Library/Caches"
        } else {
            "Library/Application Support"
        };
        return Ok(home.join(base).join("Pulso/spotify"));
    }
    let (variable, fallback) = if cache {
        ("XDG_CACHE_HOME", ".cache")
    } else {
        ("XDG_DATA_HOME", ".local/share")
    };
    let base = absolute_env(variable)
        .or_else(|| home_dir().map(|home| home.join(fallback)))
        .context(
            "Could not locate your home directory; set --data-dir and --cache-dir explicitly",
        )?;
    Ok(base.join("pulso/spotify"))
}

pub fn private_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder
        .create(path)
        .with_context(|| format!("Could not create {}", path.display()))
}

pub fn private_file_options() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    options.mode(0o600);
    options
}

pub fn private_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("Missing configuration directory")?;
    private_dir(parent)?;
    let temporary = parent.join(format!(".pulso-{}.tmp", rand::thread_rng().r#gen::<u64>()));
    let mut file = private_file_options().create_new(true).open(&temporary)?;
    let result = (|| -> Result<()> {
        file.write_all(&serde_json::to_vec(value)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soloist_prefers_explicit_then_managed_copy_then_path() {
        let dir = tempfile::tempdir().unwrap();
        let managed = dir.path().join(SOLOIST_EXE);
        assert_eq!(
            resolve_soloist(None, Some(dir.path())),
            PathBuf::from(SOLOIST_EXE)
        );
        fs::write(&managed, b"").unwrap();
        assert_eq!(resolve_soloist(None, Some(dir.path())), managed);
        let explicit = dir.path().join("custom");
        assert_eq!(
            resolve_soloist(Some(explicit.clone()), Some(dir.path())),
            explicit
        );
        assert_eq!(resolve_soloist(None, None), PathBuf::from(SOLOIST_EXE));
    }

    #[test]
    fn existing_state_can_be_replaced_inside_a_unicode_directory() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Pulso 音楽").join("state.json");
        private_json(&path, &1).unwrap();
        private_json(&path, &2).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "2");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }
}
