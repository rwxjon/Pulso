use std::{
    fs,
    io::{self, Write},
    net::{IpAddr, SocketAddr, TcpStream},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

use crate::config::Config;

pub enum Request {
    Command(Value),
    StoreKey(String),
    Retry,
    Shutdown,
}
pub enum Event {
    Message(Value),
    Notice(String),
    Error(String),
}

pub struct Player {
    pub tx: Sender<Request>,
    pub rx: Receiver<Event>,
    worker: Option<JoinHandle<()>>,
}

impl Player {
    #[cfg(test)]
    pub fn fake() -> Self {
        let (tx, _) = mpsc::channel();
        let (_, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            worker: None,
        }
    }
    pub fn spawn(config: Config) -> Self {
        let (tx, requests) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let worker = thread::spawn(move || worker(config, requests, events));
        Self {
            tx,
            rx,
            worker: Some(worker),
        }
    }

    pub fn command(&self, name: &str, fields: Value) {
        let mut command = fields;
        command["type"] = json!("command");
        command["command"] = json!(name);
        let _ = self.tx.send(Request::Command(command));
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

struct Engine(Child);
impl Drop for Engine {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_some() {
            return;
        }
        // The PID belongs to this exact Child; never signal an externally attached engine.
        unsafe {
            libc::kill(self.0.id() as i32, libc::SIGTERM);
        }
        for _ in 0..10 {
            if self.0.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn worker(config: Config, requests: Receiver<Request>, events: Sender<Event>) {
    let mut engine: Option<Engine> = None;
    let mut socket: Option<WebSocket<TcpStream>> = None;
    let mut attempted = false;
    let mut last_connect = Instant::now() - Duration::from_secs(2);
    loop {
        while let Ok(request) = requests.try_recv() {
            match request {
                Request::Shutdown => return,
                Request::Retry => {
                    attempted = false;
                    last_connect = Instant::now() - Duration::from_secs(2);
                }
                Request::StoreKey(key) => match save_key(&config, &key) {
                    Ok(()) => {
                        attempted = false;
                        let _ =
                            events.send(Event::Notice("Audio key saved. Starting Spotify…".into()));
                    }
                    Err(error) => {
                        let _ = events.send(Event::Error(format!("{error:#}")));
                    }
                },
                Request::Command(command) => {
                    let result = socket
                        .as_mut()
                        .context("Audio engine is connecting; try again shortly")
                        .and_then(|ws| {
                            ws.send(Message::Text(command.to_string().into()))
                                .map_err(Into::into)
                        });
                    if let Err(error) = result {
                        let _ = events.send(Event::Error(error.to_string()));
                    }
                }
            }
        }
        if let Some(child) = engine.as_mut()
            && let Ok(Some(status)) = child.0.try_wait()
        {
            let message = if status.code() == Some(10) {
                "Soloist expired. Download a current build from Spotify."
            } else {
                "Spotify audio stopped. Open Settings (6) to enter your Soloist key or retry."
            };
            let _ = events.send(Event::Error(message.into()));
            engine = None;
            socket = None;
        }
        if socket.is_none() && last_connect.elapsed() >= Duration::from_secs(2) {
            last_connect = Instant::now();
            match connect(&config) {
                Ok(ws) => {
                    socket = Some(ws);
                    let _ = events.send(Event::Notice("Spotify audio connected".into()));
                }
                Err(_) if !attempted && engine.is_none() => {
                    attempted = true;
                    match start_engine(&config) {
                        Ok(child) => {
                            engine = Some(Engine(child));
                            let _ = events.send(Event::Notice("Starting Spotify audio…".into()));
                        }
                        Err(error) => {
                            let _ = events.send(Event::Error(format!("{error:#}")));
                        }
                    }
                }
                Err(_) => {}
            }
        }
        if let Some(ws) = socket.as_mut() {
            match ws.read() {
                Ok(Message::Text(message)) => {
                    if let Ok(value) = serde_json::from_str::<Value>(&message) {
                        let event_type = value["type"].as_str().unwrap_or_default();
                        if event_type == "auth_state" && value["logged_in"] == true {
                            for name in ["get_state", "get_queue"] {
                                let _ = ws.send(Message::Text(
                                    json!({"type":"command","command":name}).to_string().into(),
                                ));
                            }
                        }
                        if matches!(
                            event_type,
                            "track_changed"
                                | "playback_changed"
                                | "volume_changed"
                                | "options_changed"
                                | "context_changed"
                        ) {
                            let _ = ws.send(Message::Text(
                                json!({"type":"command","command":"get_state"})
                                    .to_string()
                                    .into(),
                            ));
                        }
                        let _ = events.send(Event::Message(value));
                    }
                }
                Ok(Message::Close(_)) => {
                    socket = None;
                    let _ = events.send(Event::Notice("Reconnecting Spotify audio…".into()));
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => {
                    socket = None;
                    let _ = events.send(Event::Notice("Reconnecting Spotify audio…".into()));
                }
            }
        } else {
            thread::sleep(Duration::from_millis(100));
        }
    }
}

fn connect(config: &Config) -> Result<WebSocket<TcpStream>> {
    let host: IpAddr = fs::read_to_string(config.data_dir.join("ws.addr"))?
        .trim()
        .parse()?;
    ensure!(
        host.is_loopback(),
        "The audio engine must use a loopback address"
    );
    let port: u16 = fs::read_to_string(config.data_dir.join("ws.port"))?
        .trim()
        .parse()?;
    let addr = SocketAddr::new(host, port);
    let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(300))?;
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let settings =
        tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(2_000_000));
    let (ws, _) =
        tungstenite::client::client_with_config(format!("ws://{addr}"), stream, Some(settings))?;
    Ok(ws)
}

fn start_engine(config: &Config) -> Result<Child> {
    if let Ok(pid) = fs::read_to_string(config.data_dir.join("soloist.pid"))
        && let Ok(pid) = pid.trim().parse::<u32>()
        && fs::read_link(format!("/proc/{pid}/exe"))
            .is_ok_and(|p| p.file_name().is_some_and(|n| n == "soloist"))
    {
        anyhow::bail!(
            "Soloist is already running without a reachable control connection. Close the old `pulso spotify start` terminal and retry in Settings"
        );
    }
    fs::create_dir_all(&config.cache_dir)?;
    fs::create_dir_all(&config.data_dir)?;
    let mut options = fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let log = options.open(config.cache_dir.join("player-engine.log"))?;
    Command::new(&config.soloist_bin)
        .args([
            "--device-name",
            "Pulso",
            "--ws",
            "127.0.0.1:0",
            "--cache-size",
            "256",
        ])
        .arg("--data-dir")
        .arg(&config.data_dir)
        .arg("--cache-dir")
        .arg(&config.cache_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log))
        .spawn()
        .context("Install Spotify Soloist 1.4+ to enable audio playback")
}

fn save_key(config: &Config, key: &str) -> Result<()> {
    ensure!(
        !key.is_empty() && !key.chars().any(char::is_whitespace),
        "Enter a valid Soloist API key"
    );
    fs::create_dir_all(&config.data_dir)?;
    let mut child = Command::new(&config.soloist_bin)
        .arg("setup-api-key")
        .arg("--data-dir")
        .arg(&config.data_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut input = child
        .stdin
        .take()
        .context("Could not open the key setup input")?;
    input.write_all(key.as_bytes())?;
    input.write_all(b"\n")?;
    drop(input);
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "Soloist could not save the key; check your installation"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn websocket_worker_receives_state_and_dispatches_controls() {
        let dir = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        fs::write(dir.path().join("ws.addr"), "127.0.0.1").unwrap();
        fs::write(dir.path().join("ws.port"), port.to_string()).unwrap();
        let (seen_tx, seen_rx) = mpsc::channel();
        let server = thread::spawn(move || {
            let start = Instant::now();
            let stream = loop {
                if let Ok((stream, _)) = listener.accept() {
                    break stream;
                }
                assert!(start.elapsed() < Duration::from_secs(3));
                thread::sleep(Duration::from_millis(10));
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            socket
                .send(Message::Text(
                    json!({"type":"auth_state","logged_in":true,"is_active":true})
                        .to_string()
                        .into(),
                ))
                .unwrap();
            for _ in 0..3 {
                let message = socket.read().unwrap().into_text().unwrap();
                let value: Value = serde_json::from_str(&message).unwrap();
                if value["command"] == "pause" {
                    seen_tx.send(()).unwrap();
                    return;
                }
            }
            panic!("pause command was not dispatched");
        });
        let player = Player::spawn(Config {
            soloist_bin: dir.path().join("missing"),
            data_dir: dir.path().to_owned(),
            cache_dir: dir.path().join("cache"),
        });
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < Duration::from_secs(3));
            if let Ok(Event::Message(v)) = player.rx.recv_timeout(Duration::from_millis(200))
                && v["type"] == "auth_state"
            {
                break;
            }
        }
        player.command("pause", json!({}));
        seen_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        drop(player);
        server.join().unwrap();
    }

    #[test]
    fn owned_audio_child_is_reaped_on_exit() {
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        drop(Engine(child));
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    }
}
