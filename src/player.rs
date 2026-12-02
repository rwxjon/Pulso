mod diagnostics;
mod soloist;

use std::{
    collections::HashMap,
    fs::DirBuilder,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use librespot_connect::{ConnectConfig, LoadRequest, LoadRequestOptions, PlayingTrack, Spirc};
use librespot_core::{
    Session, SessionConfig, SpotifyUri, authentication::Credentials, cache::Cache,
};
use librespot_metadata::audio::UniqueFields;
use librespot_playback::{
    audio_backend::{self, Sink, SinkResult},
    config::{AudioFormat, Bitrate, PlayerConfig},
    convert::Converter,
    decoder::AudioPacket,
    mixer::{Mixer, MixerConfig, softmixer::SoftMixer},
    player::{Player as AudioPlayer, PlayerEvent, QueueTrack},
};
use serde_json::{Value, json};
use tokio::{sync::mpsc as async_mpsc, task::JoinHandle as Task};

use crate::{
    catalog, cli::SpotifyEngine, config::Config, local, providers::spotify::SpotifyProvider,
};

pub enum Request {
    Command(Value),
    Connect(String),
    StoreSoloistKey(String),
    PlayLocal {
        id: u64,
        path: PathBuf,
        volume: u64,
        show_waveform: bool,
    },
    ShowLocalWaveform(bool),
    UseSpotify,
    Retry,
    RestartSoloist,
    Shutdown,
}

pub enum Event {
    Message(Value),
    Notice(String),
    Error(String),
    PairingFailure(&'static str),
    TrackFailure(&'static str),
    Disconnected,
    Local { id: u64, update: local::Update },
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

    pub fn spawn(config: Config, engine: SpotifyEngine, start_spotify: bool) -> Self {
        diagnostics::install();
        let (tx, requests) = async_mpsc::unbounded_channel();
        let (events, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(runtime) => {
                    runtime.block_on(worker(config, engine, start_spotify, requests, events))
                }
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
    queue: Vec<QueueTrack>,
    queued_metadata: HashMap<String, QueuedTrack>,
    loading_track: Option<(u64, SpotifyUri)>,
}

struct QueuedTrack {
    title: String,
    duration_ms: u64,
}

impl NativePlayer {
    async fn connect(config: Config, token: Option<String>, events: Sender<Event>) -> Result<Self> {
        diagnostics::reset();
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
            move || {
                Box::new(AudioOutput {
                    sink: backend(None, AudioFormat::S16),
                    events,
                })
            },
        );
        let audio_events = audio.get_player_event_channel();
        let result = tokio::time::timeout(
            Duration::from_secs(15),
            Spirc::new(
                ConnectConfig {
                    name: "Pulso".into(),
                    initial_volume,
                    emit_set_queue_events: true,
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
            queue: Vec::new(),
            queued_metadata: HashMap::new(),
            loading_track: None,
        })
    }

    fn load(&self, uri: &str, collection: Option<&str>) -> Result<()> {
        let request = load_request(uri, collection)?;
        diagnostics::reset();
        self.spirc.activate()?;
        self.spirc.load(request)?;
        Ok(())
    }

    fn emit_queue(&self, events: &Sender<Event>) {
        let upcoming: Vec<_> = self
            .queue
            .iter()
            .map(|track| {
                let info = self.queued_metadata.get(&track.uri);
                json!({"item": {
                    "uri":track.uri,
                    "entity_type":track.uri.split(':').nth(1).unwrap_or_default(),
                    "decorations":{
                        "identity":{"name":info.map_or(track.uri.as_str(), |info| &info.title)},
                        "playback":{"duration_ms":info.map_or(0, |info| info.duration_ms)}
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
                Some(uri) => self.load(uri, input["collection"].as_str())?,
                None => self.spirc.play()?,
            },
            "pause" => self.spirc.pause()?,
            "skip_next" => self.spirc.next()?,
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
                let track = SpotifyUri::from_uri(uri)?;
                ensure!(
                    matches!(track, SpotifyUri::Track { .. }),
                    "Select a Spotify track to queue"
                );
                self.spirc.activate()?;
                self.spirc.add_to_queue(track)?;
                self.queued_metadata.insert(
                    uri.into(),
                    QueuedTrack {
                        title: input["title"].as_str().unwrap_or(uri).into(),
                        duration_ms: input["duration_ms"].as_u64().unwrap_or_default(),
                    },
                );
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
            PlayerEvent::Playing { position_ms, .. } => {
                self.loading_track = None;
                self.position("playing", position_ms);
            }
            PlayerEvent::Loading {
                position_ms,
                play_request_id,
                track_id,
            } => {
                self.loading_track = Some((play_request_id, track_id));
                self.position("loading", position_ms);
            }
            PlayerEvent::Paused { position_ms, .. } => {
                self.loading_track = None;
                self.position("paused", position_ms);
            }
            PlayerEvent::Stopped { .. } => {
                self.loading_track = None;
                self.position("stopped", 0);
            }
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
            PlayerEvent::Unavailable {
                play_request_id,
                track_id,
            } if matches_load(&self.loading_track, play_request_id, &track_id) => {
                self.loading_track = None;
                self.position("stopped", 0);
                let _ = events.send(Event::TrackFailure(diagnostics::failure_message()));
            }
            PlayerEvent::SetQueue { next_tracks, .. } => {
                self.queue = next_tracks;
                self.queued_metadata
                    .retain(|uri, _| self.queue.iter().any(|track| &track.uri == uri));
                self.emit_queue(events);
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

struct AudioOutput {
    sink: Box<dyn Sink>,
    events: Sender<Event>,
}

impl AudioOutput {
    fn report<T>(&self, result: SinkResult<T>) -> SinkResult<T> {
        result.inspect_err(|_| {
            let _ = self.events.send(Event::Error(
                "Audio output failed. Check your default output and PulseAudio or PipeWire, then retry the track.".into(),
            ));
        })
    }
}

impl Sink for AudioOutput {
    fn start(&mut self) -> SinkResult<()> {
        let result = self.sink.start();
        self.report(result)
    }

    fn stop(&mut self) -> SinkResult<()> {
        let result = self.sink.stop();
        self.report(result)
    }

    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        let result = self.sink.write(packet, converter);
        self.report(result)
    }
}

fn load_request(uri: &str, collection: Option<&str>) -> Result<LoadRequest> {
    let uri = SpotifyUri::from_uri(uri)?;
    let mut options = LoadRequestOptions {
        start_playing: true,
        ..Default::default()
    };
    match uri {
        SpotifyUri::Track { .. } | SpotifyUri::Episode { .. } => {
            if let Some(collection) = collection {
                let collection = SpotifyUri::from_uri(collection)?;
                ensure!(
                    matches!(
                        collection,
                        SpotifyUri::Album { .. } | SpotifyUri::Playlist { .. }
                    ),
                    "Only an album or playlist can be used as a playback collection"
                );
                options.playing_track = Some(PlayingTrack::Uri(uri.to_uri()));
                Ok(LoadRequest::from_context_uri(collection.to_uri(), options))
            } else {
                Ok(LoadRequest::from_tracks(vec![uri.to_uri()], options))
            }
        }
        SpotifyUri::Album { .. } | SpotifyUri::Playlist { .. } => {
            Ok(LoadRequest::from_context_uri(uri.to_uri(), options))
        }
        _ => anyhow::bail!("Select a track, album, playlist, or episode to play"),
    }
}

fn matches_load(load: &Option<(u64, SpotifyUri)>, request_id: u64, track: &SpotifyUri) -> bool {
    load.as_ref()
        .is_some_and(|(id, uri)| *id == request_id && uri == track)
}

fn percent(volume: u16) -> u64 {
    (u64::from(volume) * 100 + u64::from(u16::MAX) / 2) / u64::from(u16::MAX)
}

async fn worker(
    config: Config,
    engine: SpotifyEngine,
    start_spotify: bool,
    mut requests: async_mpsc::UnboundedReceiver<Request>,
    events: Sender<Event>,
) {
    let mut native: Option<NativePlayer> = None;
    let mut soloist = (start_spotify && engine == SpotifyEngine::Soloist)
        .then(|| soloist::Handle::spawn(config.clone()));
    let mut local_file: Option<local::Handle> = None;
    let mut local_id = 0;
    let mut connecting =
        (start_spotify && engine == SpotifyEngine::Librespot && Player::has_credentials(&config))
            .then(|| tokio::spawn(NativePlayer::connect(config.clone(), None, events.clone())));
    loop {
        tokio::select! {
            request = requests.recv() => match request {
                Some(Request::Shutdown) | None => break,
                Some(Request::PlayLocal { id, path, volume, show_waveform }) => {
                    if let Some(old) = connecting.take() { old.abort(); }
                    if let Some(old) = native.take() { old.close().await; }
                    if let Some(old) = soloist.take() { old.stop().await; }
                    if let Some(old) = local_file.take() { old.stop().await; }
                    local_id = id;
                    local_file = Some(local::Handle::start(path, volume, show_waveform));
                }
                Some(Request::ShowLocalWaveform(show)) => {
                    if let Some(file) = &local_file {
                        file.send(local::Control::ShowWaveform(show));
                    }
                }
                Some(Request::UseSpotify) => {
                    if let Some(old) = local_file.take() { old.stop().await; }
                }
                Some(Request::Connect(token)) if engine == SpotifyEngine::Librespot => {
                    if let Some(old) = local_file.take() { old.stop().await; }
                    if let Some(old) = connecting.take() { old.abort(); }
                    if let Some(old) = native.take() { old.close().await; }
                    connecting = Some(tokio::spawn(NativePlayer::connect(config.clone(), Some(token), events.clone())));
                }
                Some(Request::Connect(_)) => {}
                Some(Request::StoreSoloistKey(key)) if engine == SpotifyEngine::Soloist => {
                    if let Some(old) = local_file.take() { old.stop().await; }
                    if let Some(old) = soloist.take() { old.stop().await; }
                    let provider = SpotifyProvider { config: config.clone() };
                    match tokio::task::spawn_blocking(move || provider.store_key(&key, true)).await {
                        Ok(Ok(())) => soloist = Some(soloist::Handle::spawn(config.clone())),
                        Ok(Err(error)) => { let _ = events.send(Event::Error(format!("Could not save the Soloist API key: {error:#}"))); }
                        Err(_) => { let _ = events.send(Event::Error("Could not run Soloist API key setup.".into())); }
                    }
                }
                Some(Request::StoreSoloistKey(_)) => {}
                Some(Request::RestartSoloist) if engine == SpotifyEngine::Soloist => {
                    if let Some(old) = soloist.take() { old.stop().await; }
                    soloist = Some(soloist::Handle::spawn(config.clone()));
                }
                Some(Request::RestartSoloist) => {}
                Some(Request::Retry) if engine == SpotifyEngine::Soloist => {
                    if local_file.is_none() && soloist.is_none() {
                        soloist = Some(soloist::Handle::spawn(config.clone()));
                    }
                }
                Some(Request::Retry) if local_file.is_none() && connecting.is_none() && native.is_none() => {
                    connecting = Some(tokio::spawn(NativePlayer::connect(config.clone(), None, events.clone())));
                }
                Some(Request::Retry) => {}
                Some(Request::Command(input)) => {
                    if let Some(file) = &local_file {
                        match input["command"].as_str().unwrap_or_default() {
                            "play" => file.send(local::Control::Play),
                            "pause" => file.send(local::Control::Pause),
                            "seek" => file.send(local::Control::Seek(input["position_ms"].as_u64().unwrap_or(0))),
                            "set_volume" => file.send(local::Control::Volume(input["volume"].as_u64().unwrap_or(100))),
                            _ => {}
                        }
                    } else if let Some(player) = &soloist {
                        player.command(input);
                    } else if let Some(player) = &mut native {
                        if let Err(error) = player.command(input, &events) {
                            let _ = events.send(Event::Error(error.to_string()));
                        }
                    } else if input["command"] != "get_queue" {
                        let _ = events.send(Event::Notice("Audio is offline. Open Settings (6) to connect.".into()));
                    }
                }
            },
            event = async { soloist.as_mut().expect("guarded").rx.recv().await }, if soloist.is_some() => {
                if let Some(event) = event {
                    let _ = events.send(event);
                } else {
                    soloist = None;
                }
            },
            update = async { local_file.as_mut().expect("guarded").rx.recv().await }, if local_file.is_some() => {
                if let Some(update) = update {
                    let _ = events.send(Event::Local { id: local_id, update });
                } else {
                    local_file = None;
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
    if let Some(file) = local_file {
        file.stop().await;
    }
    if let Some(player) = soloist {
        player.stop().await;
    }
    if let Some(player) = native {
        player.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_load_starts_on_the_selected_track() {
        let track = "spotify:track:0123456789abcdefghijAB";
        let playlist = "spotify:playlist:0123456789abcdefghijCD";
        let request = load_request(track, Some(playlist)).unwrap();
        assert!(request.start_playing);
        assert!(matches!(&request.playing_track, Some(PlayingTrack::Uri(uri)) if uri == track));
        assert!(load_request(track, None).unwrap().playing_track.is_none());
        assert!(load_request(track, Some(track)).is_err());
    }

    #[test]
    fn a_failed_preload_cannot_replace_the_current_track_state() {
        let current = SpotifyUri::from_uri("spotify:track:0123456789abcdefghijAB").unwrap();
        let next = SpotifyUri::from_uri("spotify:track:0123456789abcdefghijCD").unwrap();
        let load = Some((9, current.clone()));
        assert!(matches_load(&load, 9, &current));
        assert!(!matches_load(&load, 9, &next));
        assert!(!matches_load(&load, 8, &current));
        assert!(!matches_load(&None, 9, &current));
    }
}
