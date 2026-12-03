mod soloist;

use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

use serde_json::{Value, json};
use tokio::sync::mpsc as async_mpsc;

#[cfg(target_os = "linux")]
use std::path::PathBuf;

use crate::{config::Config, local, providers::spotify::SpotifyProvider};

pub enum Request {
    Command(Value),
    StoreSoloistKey(String),
    PlayLocal {
        id: u64,
        #[cfg(target_os = "linux")]
        path: PathBuf,
        #[cfg(target_os = "linux")]
        volume: u64,
        #[cfg(target_os = "linux")]
        show_waveform: bool,
    },
    #[cfg(target_os = "linux")]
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

    pub fn spawn(config: Config, start_spotify: bool) -> Self {
        let (tx, requests) = async_mpsc::unbounded_channel();
        let (events, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(worker(config, start_spotify, requests, events)),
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

#[cfg(target_os = "linux")]
async fn worker(
    config: Config,
    start_spotify: bool,
    mut requests: async_mpsc::UnboundedReceiver<Request>,
    events: Sender<Event>,
) {
    let mut soloist = start_spotify.then(|| soloist::Handle::spawn(config.clone()));
    let mut local_file: Option<local::Handle> = None;
    let mut local_id = 0;
    loop {
        tokio::select! {
            request = requests.recv() => match request {
                Some(Request::Shutdown) | None => break,
                Some(Request::PlayLocal { id, path, volume, show_waveform }) => {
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
                Some(Request::StoreSoloistKey(key)) => {
                    if let Some(old) = local_file.take() { old.stop().await; }
                    save_soloist_key(&mut soloist, &config, key, &events).await;
                }
                Some(Request::RestartSoloist) => {
                    if let Some(old) = soloist.take() { old.stop().await; }
                    soloist = Some(soloist::Handle::spawn(config.clone()));
                }
                Some(Request::Retry) => {
                    if local_file.is_none() && soloist.is_none() {
                        soloist = Some(soloist::Handle::spawn(config.clone()));
                    }
                }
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
                    } else if input["command"] != "get_queue" {
                        let _ = events.send(Event::Notice("Audio is offline. Open Services to connect.".into()));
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
        }
    }
    if let Some(file) = local_file {
        file.stop().await;
    }
    if let Some(player) = soloist {
        player.stop().await;
    }
}

async fn save_soloist_key(
    soloist: &mut Option<soloist::Handle>,
    config: &Config,
    key: String,
    events: &Sender<Event>,
) {
    if let Some(old) = soloist.take() {
        old.stop().await;
    }
    let provider = SpotifyProvider {
        config: config.clone(),
    };
    match tokio::task::spawn_blocking(move || provider.store_key(&key, true)).await {
        Ok(Ok(())) => *soloist = Some(soloist::Handle::spawn(config.clone())),
        Ok(Err(error)) => {
            let _ = events.send(Event::Error(format!(
                "Could not save the Soloist API key: {error:#}"
            )));
        }
        Err(_) => {
            let _ = events.send(Event::Error("Could not run Soloist API key setup.".into()));
        }
    }
}

#[cfg(not(target_os = "linux"))]
async fn worker(
    config: Config,
    start_spotify: bool,
    mut requests: async_mpsc::UnboundedReceiver<Request>,
    events: Sender<Event>,
) {
    let mut soloist = start_spotify.then(|| soloist::Handle::spawn(config.clone()));
    loop {
        tokio::select! {
            request = requests.recv() => match request {
                Some(Request::Shutdown) | None => break,
                Some(Request::StoreSoloistKey(key)) => {
                    save_soloist_key(&mut soloist, &config, key, &events).await;
                }
                Some(Request::RestartSoloist) => {
                    if let Some(old) = soloist.take() { old.stop().await; }
                    soloist = Some(soloist::Handle::spawn(config.clone()));
                }
                Some(Request::Retry) => {
                    soloist.get_or_insert_with(|| soloist::Handle::spawn(config.clone()));
                }
                Some(Request::Command(input)) => {
                    if let Some(player) = &soloist {
                        player.command(input);
                    } else if input["command"] != "get_queue" {
                        let _ = events.send(Event::Notice("Audio is offline. Open Services to connect.".into()));
                    }
                }
                Some(Request::PlayLocal { id }) => {
                    let _ = events.send(Event::Local {
                        id,
                        update: local::Update::Error("Local file playback is available on Linux.".into()),
                    });
                }
                Some(Request::UseSpotify) => {}
            },
            event = async { soloist.as_mut().expect("guarded").rx.recv().await }, if soloist.is_some() => {
                if let Some(event) = event {
                    let _ = events.send(event);
                } else {
                    soloist = None;
                }
            },
        }
    }
    if let Some(player) = soloist {
        player.stop().await;
    }
}
