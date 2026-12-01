use std::{env, path::PathBuf};

use anyhow::{Context, Result, ensure};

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
