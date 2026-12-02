use super::{Event, diagnostics};
use crate::{
    catalog,
    config::{Config, private_dir},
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
use std::{collections::HashMap, sync::mpsc::Sender, time::Duration};
use tokio::{sync::mpsc as async_mpsc, task::JoinHandle as Task};

pub(super) struct NativePlayer {
    spirc: Spirc,
    pub(super) session: Session,
    pub(super) task: Task<()>,
    pub(super) audio_events: async_mpsc::UnboundedReceiver<PlayerEvent>,
    pub(super) state: Value,
    queue: Vec<QueueTrack>,
    queued_metadata: HashMap<String, QueuedTrack>,
    loading_track: Option<(u64, SpotifyUri)>,
}

struct QueuedTrack {
    title: String,
    duration_ms: u64,
}

impl NativePlayer {
    pub(super) async fn connect(
        config: Config,
        token: Option<String>,
        events: Sender<Event>,
    ) -> Result<Self> {
        diagnostics::reset();
        let data = config.data_dir.join("native");
        let audio = config.cache_dir.join("native");
        private_dir(&data)?;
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

    pub(super) fn command(&mut self, input: Value, events: &Sender<Event>) -> Result<()> {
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

    pub(super) fn event(&mut self, event: PlayerEvent, events: &Sender<Event>) {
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

    pub(super) async fn close(mut self) {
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
