use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail, ensure};

use crate::{
    cli::{RepeatMode, Switch},
    config::Config,
    provider::{Capabilities, MusicProvider, PlaybackCommand},
};

pub struct SpotifyProvider {
    pub config: Config,
}

impl SpotifyProvider {
    pub fn version_command(&self) -> Command {
        let mut command = Command::new(&self.config.soloist_bin);
        command.arg("--version");
        command
    }

    pub fn control_command(&self, args: &[String]) -> Command {
        let mut command = Command::new(&self.config.soloist_bin);
        command
            .arg("ctl")
            .args(args)
            .arg("--data-dir")
            .arg(&self.config.data_dir);
        command
    }

    pub fn version(&self) -> Result<()> {
        run_inherited(&mut self.version_command())
    }

    pub fn setup(&self, key: &str) -> Result<()> {
        self.store_key(key, false)
    }

    pub(crate) fn store_key(&self, key: &str, quiet: bool) -> Result<()> {
        ensure!(
            !key.is_empty() && !key.chars().any(char::is_whitespace),
            "API key must be a non-empty single value"
        );
        private_dir(&self.config.data_dir)?;
        // Soloist 1.4+ stores the key itself. Never place it in argv or Pulso logs.
        let mut command = Command::new(&self.config.soloist_bin);
        command
            .arg("setup-api-key")
            .arg("--data-dir")
            .arg(&self.config.data_dir)
            .stdin(Stdio::piped());
        if quiet {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
        let mut child = command
            .spawn()
            .context("Could not start Soloist 1.4+; install it and check --soloist-bin")?;
        let write_result = (|| -> Result<()> {
            let mut input = child
                .stdin
                .take()
                .context("Could not open Soloist's input")?;
            input
                .write_all(key.as_bytes())
                .context("Could not send the key to Soloist")?;
            input.write_all(b"\n")?;
            Ok(())
        })();
        let status = child.wait().context("Could not wait for Soloist")?;
        write_result?;
        check_status(status)
    }

    pub fn start(
        &self,
        name: &str,
        audio_device: Option<&str>,
        cache_size_mb: u32,
        pair_only: bool,
    ) -> Result<()> {
        let mut command = self.engine_command(name, audio_device, cache_size_mb, pair_only)?;
        eprintln!("Starting Spotify Soloist as {name}. Stop with Ctrl+C.");
        run_inherited(&mut command)
    }

    pub(crate) fn engine_command(
        &self,
        name: &str,
        audio_device: Option<&str>,
        cache_size_mb: u32,
        pair_only: bool,
    ) -> Result<Command> {
        ensure!(!name.trim().is_empty(), "Device name must not be empty");
        private_dir(&self.config.data_dir)?;
        private_dir(&self.config.cache_dir)?;
        let mut command = Command::new(&self.config.soloist_bin);
        command
            .arg("--device-name")
            .arg(name)
            .arg("--data-dir")
            .arg(&self.config.data_dir)
            .arg("--cache-dir")
            .arg(&self.config.cache_dir)
            .arg("--cache-size")
            .arg(cache_size_mb.to_string());
        if pair_only {
            command.arg("--pair");
        } else {
            // The local API has no built-in authentication. Never bind publicly.
            command.arg("--ws").arg("127.0.0.1:0");
        }
        if let Some(device) = audio_device {
            command.arg("--audio-device").arg(device);
        }
        Ok(command)
    }
}

impl MusicProvider for SpotifyProvider {
    fn id(&self) -> &'static str {
        "spotify"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            playback: true,
            queue: true,
            search: false,
            library: false,
            lossless_engine: true,
        }
    }

    fn execute(&self, command: PlaybackCommand) -> Result<()> {
        let args = control_args(command)?;
        run_inherited(&mut self.control_command(&args))
    }
}

fn control_args(command: PlaybackCommand) -> Result<Vec<String>> {
    let args: Vec<String> = match command {
        PlaybackCommand::Status => vec!["status".into()],
        PlaybackCommand::Now { json: false } => vec!["now".into()],
        PlaybackCommand::Now { json: true } => vec!["now".into(), "--json".into()],
        PlaybackCommand::Play(reference) => {
            let mut args = vec!["play".into()];
            if let Some(reference) = reference {
                args.push(normalize_reference(&reference, false)?);
            }
            args
        }
        PlaybackCommand::Pause => vec!["pause".into()],
        PlaybackCommand::Next => vec!["next".into()],
        PlaybackCommand::Previous => vec!["prev".into()],
        PlaybackCommand::Seek { seconds } => vec![
            "seek".into(),
            seconds
                .checked_mul(1000)
                .context("Seek position is too large")?
                .to_string(),
        ],
        PlaybackCommand::Volume(percent) => vec!["volume".into(), percent.to_string()],
        PlaybackCommand::Queue { limit } => vec!["queue".into(), limit.to_string()],
        PlaybackCommand::Enqueue(reference) => vec![
            "add-to-queue".into(),
            normalize_reference(&reference, true)?,
        ],
        PlaybackCommand::Shuffle(mode) => vec![
            "shuffle".into(),
            match mode {
                Switch::On => "on",
                Switch::Off => "off",
            }
            .into(),
        ],
        PlaybackCommand::Repeat(mode) => vec![
            "repeat".into(),
            match mode {
                RepeatMode::Off => "off",
                RepeatMode::All => "context",
                RepeatMode::One => "track",
            }
            .into(),
        ],
        PlaybackCommand::Activate => vec!["activate".into()],
    };
    Ok(args)
}

pub(crate) fn normalize_reference(input: &str, track_only: bool) -> Result<String> {
    let (kind, id) = if let Some(uri) = input.strip_prefix("spotify:") {
        uri.split_once(':').context("Expected spotify:TYPE:ID")?
    } else if let Some(path) = input.strip_prefix("https://open.spotify.com/") {
        let path = path
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .trim_end_matches('/');
        let path = if path.starts_with("intl-") {
            path.split_once('/')
                .context("Spotify link is missing a track, album, playlist, or episode")?
                .1
        } else {
            path
        };
        path.split_once('/')
            .context("Spotify link is missing an ID")?
    } else {
        bail!("Use a spotify:TYPE:ID URI or an https://open.spotify.com/ link");
    };
    ensure!(
        matches!(kind, "track" | "album" | "playlist" | "episode"),
        "Unsupported Spotify item type: {kind}"
    );
    ensure!(
        !track_only || kind == "track",
        "Only tracks can be added to the queue"
    );
    ensure!(
        id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric()),
        "Spotify IDs must contain 22 ASCII letters or digits"
    );
    Ok(format!("spotify:{kind}:{id}"))
}

fn private_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .with_context(|| format!("Could not create {}", path.display()))
}

fn run_inherited(command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .context("Could not launch Spotify Soloist; install it separately or set --soloist-bin")?;
    // Both Pulso and Soloist are in the terminal foreground process group.
    // Ctrl+C interrupts both; there is no detached playback process to orphan.
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if status.signal() == Some(2) {
            return Ok(());
        }
    }
    check_status(status)
}

fn check_status(status: std::process::ExitStatus) -> Result<()> {
    if status.success() {
        return Ok(());
    }
    if status.code() == Some(10) {
        bail!(
            "This Soloist build has expired. Download a new build from Spotify; see docs/SPOTIFY.md"
        );
    }
    bail!("Soloist exited with {status}. Run `pulso doctor` and check its message above")
}
