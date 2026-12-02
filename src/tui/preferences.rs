use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::config::{private_dir, private_file_options, private_json};

use super::theme::Theme;

const FILE: &str = "preferences.json";

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub theme: Theme,
    pub show_waveform: bool,
    pub local_volume: u64,
    local_folder: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            show_waveform: true,
            local_volume: 100,
            local_folder: None,
            extra: Map::new(),
        }
    }
}

impl Preferences {
    pub fn load(dir: &Path) -> Result<Self> {
        match fs::read(dir.join(FILE)) {
            Ok(contents) => {
                let mut prefs: Self = serde_json::from_slice(&contents)?;
                prefs.local_volume = prefs.local_volume.min(100);
                Ok(prefs)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn local_folder(&self) -> Option<PathBuf> {
        Url::parse(self.local_folder.as_deref()?)
            .ok()?
            .to_file_path()
            .ok()
    }

    fn apply(&mut self, change: Change) {
        match change {
            Change::Theme(theme) => self.theme = theme,
            Change::Waveform(show) => self.show_waveform = show,
            Change::LocalVolume(volume) => self.local_volume = volume.min(100),
            Change::LocalFolder(path) => {
                if let Ok(url) = Url::from_directory_path(path) {
                    self.local_folder = Some(url.into());
                }
            }
        }
    }
}

pub(super) enum Change {
    Theme(Theme),
    Waveform(bool),
    LocalVolume(u64),
    LocalFolder(PathBuf),
}

pub(super) struct Writer {
    requests: Option<Sender<Change>>,
    pub errors: Receiver<()>,
    task: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn start(dir: PathBuf) -> Self {
        let (tx, requests) = mpsc::channel();
        let (notify, errors) = mpsc::channel();
        let task = thread::spawn(move || {
            for change in &requests {
                let changes = std::iter::once(change).chain(requests.try_iter());
                if update(&dir, changes).is_err() && notify.send(()).is_err() {
                    break;
                }
            }
        });
        Self {
            requests: Some(tx),
            errors,
            task: Some(task),
        }
    }

    pub fn save(&self, change: Change) {
        if let Some(requests) = &self.requests {
            let _ = requests.send(change);
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}

fn update(dir: &Path, changes: impl Iterator<Item = Change>) -> Result<()> {
    private_dir(dir)?;
    // Keep the lock separate so that replacing the JSON keeps concurrent writers serialized.
    let lock = private_file_options()
        .create(true)
        .truncate(false)
        .open(dir.join(".preferences.lock"))?;
    lock.lock()?;
    let mut prefs = Preferences::load(dir)?;
    for change in changes {
        prefs.apply(change);
    }
    private_json(&dir.join(FILE), &prefs)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::{
        ffi::OsStr,
        os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    };

    #[test]
    fn queued_changes_survive_shutdown_and_merge_across_instances() {
        let root = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let folder = root.path().join(OsStr::from_bytes(b"Music \xff"));
        #[cfg(not(unix))]
        let folder = root.path().join("Music 日本語");
        let dir = root.path().join("state");
        assert!(Preferences::load(&dir).unwrap().show_waveform);
        private_json(
            &dir.join(FILE),
            &serde_json::json!({"future_setting": "keep"}),
        )
        .unwrap();
        assert_eq!(Preferences::load(&dir).unwrap().theme, Theme::Gruvbox);
        let first = Writer::start(dir.clone());
        let second = Writer::start(dir.clone());
        first.save(Change::Waveform(false));
        first.save(Change::Theme(Theme::Classic));
        first.save(Change::LocalFolder(folder.clone()));
        second.save(Change::LocalVolume(75));
        drop(first);
        drop(second);

        let loaded = Preferences::load(&dir).unwrap();
        assert_eq!(loaded.theme, Theme::Classic);
        assert!(!loaded.show_waveform);
        assert_eq!(loaded.local_volume, 75);
        assert_eq!(loaded.local_folder(), Some(folder));
        assert_eq!(loaded.extra["future_setting"], "keep");
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(dir.join(FILE)).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
