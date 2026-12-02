use std::io::{self, Read};

use anyhow::{Context, Result, ensure};

use crate::{
    cli::{Cli, Command, ProviderId, SpotifyCommand},
    config::Config,
    doctor,
    provider::{MusicProvider, PlaybackCommand},
    providers::spotify::SpotifyProvider,
};

pub fn run(cli: Cli) -> Result<()> {
    let provider = match cli.provider {
        ProviderId::Spotify => SpotifyProvider {
            config: Config::from_cli(&cli)?,
        },
    };
    let command = match cli.command.unwrap_or(Command::Ui) {
        Command::Ui => {
            ensure!(
                cfg!(target_os = "linux") || cli.music_dir.is_none(),
                "Local file playback is available on Linux. Start Pulso without --music-dir or PULSO_MUSIC_DIR to use Soloist."
            );
            return crate::tui::run(
                provider.config,
                cli.client_id,
                cli.music_dir,
                cli.spotify_engine,
            );
        }
        Command::Doctor => return doctor::run(&provider),
        Command::Paths => {
            let config = &provider.config;
            println!("data={}", config.data_dir.display());
            println!("cache={}", config.cache_dir.display());
            if let Some(dir) = crate::config::managed_bin_dir() {
                println!("soloist_dir={}", dir.display());
            }
            println!("soloist={}", config.soloist_bin.display());
            if let Some(build) = crate::updates::soloist_build(config) {
                println!("soloist_version={}", build.version);
                println!("soloist_days_left={}", build.days_left);
            }
            return Ok(());
        }
        Command::Providers => {
            let capabilities = provider.capabilities();
            println!("PROVIDER  PLAYBACK  QUEUE  SEARCH  LIBRARY  LOSSLESS ENGINE");
            println!(
                "{:<9} {:<9} {:<6} {:<7} {:<8} {}",
                provider.id(),
                yes(capabilities.playback),
                yes(capabilities.queue),
                yes(capabilities.search),
                yes(capabilities.library),
                yes(capabilities.lossless_engine)
            );
            println!("\nEngine capability only. Current stream quality is unverified.");
            return Ok(());
        }
        Command::Spotify { command } => {
            return match command {
                SpotifyCommand::Version => provider.version(),
                SpotifyCommand::Setup { stdin } => {
                    let key = if stdin {
                        let mut key = String::new();
                        io::stdin()
                            .take(16385)
                            .read_to_string(&mut key)
                            .context("Could not read the API key from stdin")?;
                        ensure!(key.len() <= 16384, "API key input is too large");
                        key.trim_end_matches(['\r', '\n']).to_owned()
                    } else {
                        rpassword::prompt_password("Spotify Soloist API key (hidden): ").context("Could not read a hidden terminal prompt; use --stdin with a secret manager")?
                    };
                    provider.setup(&key)
                }
                SpotifyCommand::Start {
                    device_name,
                    audio_device,
                    cache_size_mb,
                } => provider.start(&device_name, audio_device.as_deref(), cache_size_mb, false),
                SpotifyCommand::Pair { device_name } => {
                    provider.start(&device_name, None, 256, true)
                }
            };
        }
        Command::Status => PlaybackCommand::Status,
        Command::Now { json } => PlaybackCommand::Now { json },
        Command::Play { reference } => PlaybackCommand::Play(reference),
        Command::Pause => PlaybackCommand::Pause,
        Command::Next => PlaybackCommand::Next,
        Command::Prev => PlaybackCommand::Previous,
        Command::Seek { seconds } => PlaybackCommand::Seek { seconds },
        Command::Volume { percent } => PlaybackCommand::Volume(percent),
        Command::Queue { limit } => PlaybackCommand::Queue { limit },
        Command::Enqueue { reference } => PlaybackCommand::Enqueue(reference),
        Command::Shuffle { mode } => PlaybackCommand::Shuffle(mode),
        Command::Repeat { mode } => PlaybackCommand::Repeat(mode),
        Command::Activate => PlaybackCommand::Activate,
    };
    provider.execute(command)
}

fn yes(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}
