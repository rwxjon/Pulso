use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(
    version,
    about = "Your music, from the terminal.",
    after_help = "Run pulso without a command to open the interactive player.\nUse / to search, Space to play/pause, and ? for shortcuts."
)]
pub struct Cli {
    /// Audio provider (additional providers are planned).
    #[arg(long, global = true, value_enum, default_value_t = ProviderId::Spotify)]
    pub provider: ProviderId,

    /// Path to the Spotify Soloist executable (default: the copy installed by
    /// scripts/install, then soloist on PATH; see `pulso paths`).
    #[arg(long, global = true, env = "PULSO_SOLOIST_BIN")]
    pub soloist_bin: Option<PathBuf>,

    /// Spotify audio engine used by the terminal player.
    #[arg(
        long,
        global = true,
        value_enum,
        env = "PULSO_SPOTIFY_ENGINE",
        default_value_t
    )]
    pub spotify_engine: SpotifyEngine,

    /// Spotify state directory, including credentials (defaults to your platform's user data folder).
    #[arg(long, global = true, env = "PULSO_DATA_DIR")]
    pub data_dir: Option<PathBuf>,

    /// Spotify audio cache directory (defaults to your platform's user cache folder).
    #[arg(long, global = true, env = "PULSO_CACHE_DIR")]
    pub cache_dir: Option<PathBuf>,

    /// Spotify Web API Client ID for search and your library (not a client secret).
    #[arg(long, global = true, env = "PULSO_SPOTIFY_CLIENT_ID")]
    pub client_id: Option<String>,

    /// Open the local-file browser at a directory (Linux).
    #[arg(long, global = true, env = "PULSO_MUSIC_DIR")]
    pub music_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ProviderId {
    Spotify,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum SpotifyEngine {
    #[default]
    Soloist,
    // Built in only with `--features librespot` (Linux).
    #[cfg_attr(not(librespot_engine), value(skip))]
    Librespot,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Open the full-screen terminal player (the default).
    Ui,
    /// Check the playback engine, audio session, and daemon connection.
    Doctor,
    /// List implemented providers and their capabilities.
    Providers,
    /// Print the folders and the Soloist executable Pulso uses, as key=value lines.
    Paths,
    /// Show Spotify daemon and connection status (no login needed).
    Status,
    /// Show the current track and playback state.
    Now {
        /// Emit the engine's original playback_state JSON.
        #[arg(long)]
        json: bool,
    },
    /// Resume, or play a Spotify URI or open.spotify.com link.
    Play { reference: Option<String> },
    /// Pause playback.
    Pause,
    /// Skip to the next track.
    Next,
    /// Go to the previous track or restart the current track.
    Prev,
    /// Seek to an absolute position, in whole seconds.
    Seek {
        #[arg(value_parser = clap::value_parser!(u64).range(0..=u64::MAX / 1000))]
        seconds: u64,
    },
    /// Set playback volume, from 0 to 100.
    Volume {
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        percent: u8,
    },
    /// Show upcoming tracks.
    Queue {
        #[arg(default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
    },
    /// Add a Spotify track URI or link to the queue.
    Enqueue { reference: String },
    /// Enable or disable shuffle.
    Shuffle { mode: Switch },
    /// Set repeat mode.
    Repeat { mode: RepeatMode },
    /// Make this player the active Spotify Connect device.
    Activate,
    /// Spotify engine setup and lifecycle commands.
    Spotify {
        #[command(subcommand)]
        command: SpotifyCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum SpotifyCommand {
    /// Save your Soloist API key locally using a hidden terminal prompt.
    Setup {
        /// Read the key from stdin instead (for use with a secret manager).
        #[arg(long)]
        stdin: bool,
    },
    /// Run the audio engine in the foreground; stop it with Ctrl+C.
    Start {
        #[arg(long, default_value = "Pulso")]
        device_name: String,
        /// PipeWire node name or ID on Linux.
        #[arg(long)]
        audio_device: Option<String>,
        /// Maximum disk cache in MiB (minimum 100; unlimited caches are not enabled).
        #[arg(long, default_value_t = 256, value_parser = clap::value_parser!(u32).range(100..))]
        cache_size_mb: u32,
    },
    /// Pair through Spotify Connect, save the session, then exit.
    Pair {
        #[arg(long, default_value = "Pulso")]
        device_name: String,
    },
    /// Show the installed playback engine version.
    Version,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Switch {
    On,
    Off,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum RepeatMode {
    Off,
    All,
    One,
}
