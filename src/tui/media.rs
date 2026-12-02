use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use mpris_server::{Metadata, PlaybackStatus, Player, Time, TrackId};
use tokio::{sync::watch, task::LocalSet};

use crate::catalog::MediaItem;

pub(super) enum Action {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    Seek(i64),
    Position(TrackId, u64),
    Volume(u64),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub item: MediaItem,
    pub position_ms: u64,
    pub received: Instant,
    pub volume: u64,
    pub playing: bool,
    pub ended: bool,
    pub can_play: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

impl Snapshot {
    fn position(&self) -> Time {
        let elapsed = if self.playing {
            self.received.elapsed().as_millis() as u64
        } else {
            0
        };
        let mut position = self.position_ms.saturating_add(elapsed);
        if self.item.duration_ms > 0 {
            position = position.min(self.item.duration_ms);
        }
        time(position)
    }

    fn metadata(&self) -> Metadata {
        if self.item.uri.is_empty() {
            return Metadata::new();
        }
        let mut metadata = Metadata::builder()
            .trackid(track_id(&self.item.uri))
            .title(&self.item.title);
        if self.item.duration_ms > 0 {
            metadata = metadata.length(time(self.item.duration_ms));
        }
        if !self.item.artist.is_empty() {
            metadata = metadata.artist([self.item.artist.as_str()]);
        }
        if !self.item.album.is_empty() {
            metadata = metadata.album(&self.item.album);
        }
        if let Some(url) = self
            .item
            .cover_url
            .as_deref()
            .and_then(super::cover::trusted_url)
        {
            metadata = metadata.art_url(url.as_str());
        }
        metadata.build()
    }
}

pub(super) fn track_id(uri: &str) -> TrackId {
    let mut hasher = DefaultHasher::new();
    uri.hash(&mut hasher);
    TrackId::try_from(format!(
        "/org/mpris/MediaPlayer2/track/{:016x}",
        hasher.finish()
    ))
    .expect("a hexadecimal hash produces a valid D-Bus path")
}

fn time(ms: u64) -> Time {
    Time::from_millis(ms.min(i64::MAX as u64 / 1000) as i64)
}

pub(super) struct Controller {
    pub actions: Receiver<Action>,
    snapshots: watch::Sender<Option<Snapshot>>,
}

impl Controller {
    pub fn spawn() -> Option<Self> {
        if !cfg!(target_os = "linux") || std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
            return None;
        }
        let (actions, rx) = mpsc::channel();
        let (snapshots, updates) = watch::channel(None);
        thread::Builder::new()
            .name("pulso-mpris".into())
            .spawn(move || {
                if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    let _ = LocalSet::new().block_on(&runtime, serve(actions, updates));
                }
            })
            .ok()?;
        Some(Self {
            actions: rx,
            snapshots,
        })
    }

    pub fn publish(&self, make_snapshot: impl FnOnce() -> Snapshot) {
        if self.snapshots.is_closed() {
            return;
        }
        self.snapshots.send_if_modified(|previous| {
            let snapshot = make_snapshot();
            if previous.as_ref() == Some(&snapshot) {
                return false;
            }
            *previous = Some(snapshot);
            true
        });
    }
}

async fn serve(
    actions: Sender<Action>,
    mut updates: watch::Receiver<Option<Snapshot>>,
) -> mpris_server::zbus::Result<()> {
    let player = Player::builder("pulso")
        .identity("Pulso")
        .can_control(true)
        .can_play(false)
        .can_pause(false)
        .can_seek(false)
        .can_go_next(false)
        .can_go_previous(false)
        .build()
        .await?;
    let send = |action: fn() -> Action| {
        let tx = actions.clone();
        move |_: &Player| {
            let _ = tx.send(action());
        }
    };
    player.connect_play(send(|| Action::Play));
    player.connect_pause(send(|| Action::Pause));
    player.connect_play_pause(send(|| Action::Toggle));
    player.connect_next(send(|| Action::Next));
    player.connect_previous(send(|| Action::Previous));
    player.connect_stop(send(|| Action::Stop));
    let seek = actions.clone();
    player.connect_seek(move |_, delta| {
        let _ = seek.send(Action::Seek(delta.as_millis()));
    });
    let position = actions.clone();
    player.connect_set_position(move |_, id, time| {
        if let Ok(ms) = u64::try_from(time.as_millis()) {
            let _ = position.send(Action::Position(id.clone(), ms));
        }
    });
    player.connect_set_volume(move |_, volume| {
        if volume.is_finite() {
            let _ = actions.send(Action::Volume(
                (volume.clamp(0.0, 1.0) * 100.0).round() as u64
            ));
        }
    });
    let server = tokio::task::spawn_local(player.run());
    let mut previous: Option<Snapshot> = None;
    loop {
        let snapshot = updates.borrow_and_update().clone();
        let mut playing = false;
        if let Some(snapshot) = snapshot {
            let has_item = !snapshot.item.uri.is_empty();
            playing = snapshot.playing && has_item;
            player.set_position(snapshot.position());
            if previous
                .as_ref()
                .is_none_or(|old| old.item != snapshot.item)
            {
                player.set_metadata(snapshot.metadata()).await?;
            }
            if let Some(old) = &previous
                && has_item
                && old.item.uri == snapshot.item.uri
                && old.received != snapshot.received
                && old
                    .position()
                    .as_millis()
                    .abs_diff(snapshot.position().as_millis())
                    >= 1000
            {
                player.seeked(snapshot.position()).await?;
            }
            player
                .set_playback_status(if playing {
                    PlaybackStatus::Playing
                } else if has_item && !snapshot.ended {
                    PlaybackStatus::Paused
                } else {
                    PlaybackStatus::Stopped
                })
                .await?;
            player.set_can_play(snapshot.can_play && has_item).await?;
            player.set_can_pause(snapshot.can_play && has_item).await?;
            player
                .set_can_seek(snapshot.can_play && has_item && snapshot.item.duration_ms > 0)
                .await?;
            player.set_can_go_next(snapshot.can_next).await?;
            player
                .set_can_go_previous(snapshot.can_previous && (has_item || snapshot.can_next))
                .await?;
            player.set_volume(snapshot.volume as f64 / 100.0).await?;
            previous = Some(snapshot);
        }
        let changed = loop {
            if playing {
                tokio::select! {
                    change = updates.changed() => break change,
                    () = tokio::time::sleep(Duration::from_millis(250)) => {
                        if let Some(snapshot) = &previous {
                            player.set_position(snapshot.position());
                        }
                    }
                }
            } else {
                break updates.changed().await;
            }
        };
        if changed.is_err() {
            break;
        }
    }
    server.abort();
    Ok(())
}
