use std::{
    collections::VecDeque,
    fs::DirBuilder,
    os::unix::fs::DirBuilderExt,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use librespot_connect::{ConnectConfig, LoadRequest, LoadRequestOptions, Spirc};
use librespot_core::{
    Session, SessionConfig, SpotifyUri, authentication::Credentials, cache::Cache,
};
use librespot_metadata::audio::UniqueFields;
use librespot_playback::{
    audio_backend,
    config::{AudioFormat, Bitrate, PlayerConfig},
    mixer::{Mixer, MixerConfig, softmixer::SoftMixer},
    player::{Player as AudioPlayer, PlayerEvent},
};
use serde_json::{Value, json};
use tokio::{sync::mpsc as async_mpsc, task::JoinHandle as Task};

use crate::{catalog, config::Config};

pub enum Request {
    Command(Value),
    Connect(String),
    Retry,
    Shutdown,
}

pub enum Event {
    Message(Value),
    Notice(String),
    Error(String),
    Disconnected,
}

pub struct Player {
    pub tx: async_mpsc::UnboundedSender<Request>,
    pub rx: Receiver<Event>,
    worker: Option<JoinHandle<()>>,
}

impl Player {
    #[cfg(test)]
    pub fn fake() -> Self {
        let (tx, _) = async_mpsc::unbounded_channel();
        let (_, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            worker: None,
        }
    }

    pub fn has_credentials(config: &Config) -> bool {
        config.data_dir.join("native/credentials.json").is_file()
    }

    pub fn spawn(config: Config) -> Self {
        let (tx, requests) = async_mpsc::unbounded_channel();
        let (events, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(worker(config, requests, events)),
                Err(_) => {
                    let _ = events.send(Event::Error(
                        "Could not start the native audio runtime".into(),
                    ));
                }
            }
        });
        Self {
            tx,
            rx,
            worker: Some(worker),
        }
    }

    pub fn command(&self, name: &str, mut fields: Value) {
        fields["command"] = json!(name);
        let _ = self.tx.send(Request::Command(fields));
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.tx.send(Request::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct NativePlayer {
    spirc: Spirc,
    session: Session,
    task: Task<()>,
    audio_events: async_mpsc::UnboundedReceiver<PlayerEvent>,
    state: Value,
    queue: VecDeque<QueuedTrack>,
}

struct QueuedTrack {
    uri: String,
    title: String,
    duration_ms: u64,
}

impl NativePlayer {
    async fn connect(config: Config, token: Option<String>) -> Result<Self> {
        let data = config.data_dir.join("native");
        let audio = config.cache_dir.join("native");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&data)?;
        let cache = Cache::new(
            Some(data.clone()),
            Some(data),
            Some(audio),
            Some(256 * 1024 * 1024),
        )?;
        let initial_volume = cache.volume().unwrap_or(u16::MAX / 2);
        let credentials = token
            .map(Credentials::with_access_token)
            .or_else(|| cache.credentials())
            .context("Authorize Spotify audio in Settings (6), then press e")?;
        let session = Session::new(SessionConfig::default(), Some(cache));
        let mixer = std::sync::Arc::new(SoftMixer::open(MixerConfig::default())?);
        let backend = audio_backend::find(Some("pulseaudio".into()))
            .context("PulseAudio output is unavailable")?;
        let audio = AudioPlayer::new(
            PlayerConfig {
                bitrate: Bitrate::Bitrate320,
                position_update_interval: Some(Duration::from_secs(2)),
                ..PlayerConfig::default()
            },
            session.clone(),
            mixer.get_soft_volume(),
            move || backend(None, AudioFormat::S16),
        );
        let audio_events = audio.get_player_event_channel();
        let result = tokio::time::timeout(
            Duration::from_secs(15),
            Spirc::new(
                ConnectConfig {
                    name: "Pulso".into(),
                    initial_volume,
                    ..ConnectConfig::default()
                },
                session.clone(),
                credentials,
                audio,
                mixer,
            ),
        )
        .await;
        let (spirc, task) = match result {
            Ok(Ok(connection)) => connection,
            Ok(Err(_)) => {
                session.shutdown();
                anyhow::bail!(
                    "Spotify rejected or interrupted the audio connection. Press A in Settings to authorize it again."
                );
            }
            Err(_) => {
                session.shutdown();
                anyhow::bail!("Spotify audio connection timed out. Press e in Settings to retry.");
            }
        };
        Ok(Self {
            spirc,
            session,
            task: tokio::spawn(task),
            audio_events,
            state: json!({"type":"playback_state","status":"stopped","volume":percent(initial_volume),"is_active":true}),
            queue: VecDeque::new(),
        })
    }

    fn load(&self, uri: &str) -> Result<()> {
        let uri = SpotifyUri::from_uri(uri)?;
        let options = LoadRequestOptions {
            start_playing: true,
            ..Default::default()
        };
        let request = match uri {
            SpotifyUri::Track { .. } | SpotifyUri::Episode { .. } => {
                LoadRequest::from_tracks(vec![uri.to_uri()?], options)
            }
            SpotifyUri::Album { .. } | SpotifyUri::Playlist { .. } => {
                LoadRequest::from_context_uri(uri.to_uri()?, options)
            }
            _ => anyhow::bail!("Select a track, album, playlist, or episode to play"),
        };
        self.spirc.activate()?;
        self.spirc.load(request)?;
        Ok(())
    }

    fn next(&mut self, events: &Sender<Event>) -> Result<()> {
        if let Some(track) = self.queue.front() {
            self.load(&track.uri)?;
            self.queue.pop_front();
            self.emit_queue(events);
        } else {
            self.spirc.next()?;
        }
        Ok(())
    }

    fn emit_queue(&self, events: &Sender<Event>) {
        let upcoming: Vec<_> = self
            .queue
            .iter()
            .map(|track| {
                json!({"item": {
                    "uri":track.uri,
                    "entity_type":"track",
                    "decorations":{
                        "identity":{"name":track.title},
                        "playback":{"duration_ms":track.duration_ms}
                    }
                }})
            })
            .collect();
        let _ = events.send(Event::Message(
            json!({"type":"queue_changed","upcoming":upcoming}),
        ));
    }

    fn command(&mut self, input: Value, events: &Sender<Event>) -> Result<()> {
        let enabled = input["enabled"].as_bool().unwrap_or_default();
        match input["command"].as_str().unwrap_or_default() {
            "play" => match input["uri"].as_str() {
                Some(uri) => self.load(uri)?,
                None => self.spirc.play()?,
            },
            "pause" => self.spirc.pause()?,
            "skip_next" => self.next(events)?,
            "skip_prev" => self.spirc.prev()?,
            "seek" => self.spirc.set_position_ms(
                input["position_ms"]
                    .as_u64()
                    .unwrap_or(0)
                    .min(u32::MAX.into()) as u32,
            )?,
            "set_volume" => {
                let percent = input["volume"].as_u64().unwrap_or(0).min(100);
                self.spirc
                    .set_volume(((percent * u64::from(u16::MAX) + 50) / 100) as u16)?;
            }
            "set_shuffle" => self.spirc.shuffle(enabled)?,
            "set_repeat_context" => self.spirc.repeat(enabled)?,
            "set_repeat_track" => self.spirc.repeat_track(enabled)?,
            "add_to_queue" => {
                let uri = input["uri"]
                    .as_str()
                    .context("Select a Spotify track to queue")?;
                ensure!(
                    matches!(SpotifyUri::from_uri(uri)?, SpotifyUri::Track { .. }),
                    "Select a Spotify track to queue"
                );
                self.queue.push_back(QueuedTrack {
                    uri: uri.into(),
                    title: input["title"].as_str().unwrap_or(uri).into(),
                    duration_ms: input["duration_ms"].as_u64().unwrap_or_default(),
                });
                self.emit_queue(events);
            }
            "get_queue" => self.emit_queue(events),
            _ => anyhow::bail!("Unsupported audio command"),
        }
        Ok(())
    }

    fn event(&mut self, event: PlayerEvent, events: &Sender<Event>) {
        match event {
            PlayerEvent::TrackChanged { audio_item } => {
                let (artists, album) = match &audio_item.unique_fields {
                    UniqueFields::Track { artists, album, .. } => (artists.iter().map(|artist| json!({"entity":{"decorations":{"identity":{"name":catalog::clean(&artist.name)}}}})).collect::<Vec<_>>(), album.as_str()),
                    _ => (Vec::new(), ""),
                };
                self.state["item"] = json!({
                    "uri": audio_item.uri,
                    "entity_type": if matches!(audio_item.track_id, SpotifyUri::Episode { .. }) { "episode" } else { "track" },
                    "decorations": {
                        "identity":{"name":catalog::clean(&audio_item.name)},
                        "creators":artists,
                        "parent":{"entity":{"decorations":{"identity":{"name":catalog::clean(album)}}}},
                        "playback":{"duration_ms":audio_item.duration_ms}
                    }
                });
            }
            PlayerEvent::Playing { position_ms, .. } => self.position("playing", position_ms),
            PlayerEvent::Loading { position_ms, .. } => self.position("loading", position_ms),
            PlayerEvent::Paused { position_ms, .. } => self.position("paused", position_ms),
            PlayerEvent::Stopped { .. } => self.position("stopped", 0),
            PlayerEvent::PositionChanged { position_ms, .. }
            | PlayerEvent::PositionCorrection { position_ms, .. }
            | PlayerEvent::Seeked { position_ms, .. } => {
                self.state["position"]["position_ms"] = json!(position_ms)
            }
            PlayerEvent::VolumeChanged { volume } => self.state["volume"] = json!(percent(volume)),
            PlayerEvent::ShuffleChanged { shuffle } => {
                self.state["options"]["shuffle"] = json!(shuffle)
            }
            PlayerEvent::RepeatChanged { context, track } => {
                self.state["options"]["repeat"] = json!(if track {
                    "track"
                } else if context {
                    "context"
                } else {
                    "off"
                })
            }
            PlayerEvent::Unavailable { .. } => {
                self.position("stopped", 0);
                let _ = events.send(Event::Error("Spotify could not load this track. Try another track and check your Premium account.".into()));
            }
            PlayerEvent::EndOfTrack { .. }
                if !self.queue.is_empty() && self.state["options"]["repeat"] != "track" =>
            {
                if let Err(error) = self.next(events) {
                    let _ = events.send(Event::Error(error.to_string()));
                }
                return;
            }
            _ => return,
        }
        let _ = events.send(Event::Message(self.state.clone()));
    }

    fn position(&mut self, status: &str, position_ms: u32) {
        self.state["status"] = json!(status);
        self.state["position"]["position_ms"] = json!(position_ms);
    }

    async fn close(mut self) {
        let _ = self.spirc.shutdown();
        if tokio::time::timeout(Duration::from_millis(750), &mut self.task)
            .await
            .is_err()
        {
            self.task.abort();
        }
        self.session.shutdown();
    }
}

fn percent(volume: u16) -> u64 {
    (u64::from(volume) * 100 + u64::from(u16::MAX) / 2) / u64::from(u16::MAX)
}

async fn worker(
    config: Config,
    mut requests: async_mpsc::UnboundedReceiver<Request>,
    events: Sender<Event>,
) {
    let mut native: Option<NativePlayer> = None;
    let mut connecting = Player::has_credentials(&config)
        .then(|| tokio::spawn(NativePlayer::connect(config.clone(), None)));
    loop {
        tokio::select! {
            request = requests.recv() => match request {
                Some(Request::Shutdown) | None => break,
                Some(Request::Connect(token)) => {
                    if let Some(old) = connecting.take() { old.abort(); }
                    if let Some(old) = native.take() { old.close().await; }
                    connecting = Some(tokio::spawn(NativePlayer::connect(config.clone(), Some(token))));
                }
                Some(Request::Retry) if connecting.is_none() && native.is_none() => {
                    connecting = Some(tokio::spawn(NativePlayer::connect(config.clone(), None)));
                }
                Some(Request::Retry) => {}
                Some(Request::Command(input)) => {
                    if let Some(player) = &mut native {
                        if let Err(error) = player.command(input, &events) {
                            let _ = events.send(Event::Error(error.to_string()));
                        }
                    } else if input["command"] != "get_queue" {
                        let _ = events.send(Event::Notice("Audio is offline. Open Settings (6) to connect.".into()));
                    }
                }
            },
            result = async { connecting.as_mut().expect("guarded").await }, if connecting.is_some() => {
                connecting = None;
                match result {
                    Ok(Ok(player)) => {
                        let _ = events.send(Event::Message(json!({"type":"auth_state","logged_in":true,"is_active":true})));
                        let _ = events.send(Event::Message(player.state.clone()));
                        native = Some(player);
                    }
                    Ok(Err(error)) => {
                        let _ = events.send(Event::Disconnected);
                        let _ = events.send(Event::Error(error.to_string()));
                    }
                    Err(_) => {
                        let _ = events.send(Event::Disconnected);
                        let _ = events.send(Event::Error("Native audio could not start.".into()));
                    }
                }
            },
            event = async { native.as_mut().expect("guarded").audio_events.recv().await }, if native.is_some() => {
                if let Some(event) = event && let Some(player) = &mut native {
                    player.event(event, &events);
                } else if let Some(player) = native.take() {
                    player.close().await;
                    let _ = events.send(Event::Disconnected);
                    let _ = events.send(Event::Error("Spotify audio disconnected. Press e in Settings to reconnect.".into()));
                }
            },
            _ = tokio::time::sleep(Duration::from_secs(1)), if native.is_some() => {
                if native.as_ref().is_some_and(|player| player.task.is_finished() || player.session.is_invalid())
                    && let Some(player) = native.take()
                {
                    player.close().await;
                    let _ = events.send(Event::Disconnected);
                    let _ = events.send(Event::Error("Spotify audio disconnected. Press e in Settings to reconnect.".into()));
                }
            },
        }
    }
    if let Some(task) = connecting {
        task.abort();
    }
    if let Some(player) = native {
        player.close().await;
    }
}
