use std::{
    env, fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use rand::Rng;
use serde::Serialize;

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
            .map(Ok)
            .unwrap_or_else(|| xdg_dir("XDG_DATA_HOME", ".local/share"))?;
        let cache_dir = cli
            .cache_dir
            .clone()
            .map(Ok)
            .unwrap_or_else(|| xdg_dir("XDG_CACHE_HOME", ".cache"))?;
        ensure!(
            data_dir.is_absolute(),
            "--data-dir must be an absolute path"
        );
        ensure!(
            cache_dir.is_absolute(),
            "--cache-dir must be an absolute path"
        );
        Ok(Self {
            soloist_bin: cli.soloist_bin.clone(),
            data_dir,
            cache_dir,
        })
    }
}

fn xdg_dir(variable: &str, fallback: &str) -> Result<PathBuf> {
    if let Some(base) = env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(base.join("pulso/spotify"));
    }
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .context("HOME is not an absolute path; set --data-dir and --cache-dir explicitly")?;
    Ok(home.join(fallback).join("pulso/spotify"))
}

pub fn private_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .with_context(|| format!("Could not create {}", path.display()))
}

pub fn private_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("Missing configuration directory")?;
    private_dir(parent)?;
    let temporary = parent.join(format!(".pulso-{}.tmp", rand::thread_rng().r#gen::<u64>()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = (|| -> Result<()> {
        file.write_all(&serde_json::to_vec(value)?)?;
        file.sync_all()?;
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
