use std::{
    fs,
    io::{self, Read},
    net::{IpAddr, SocketAddr, TcpStream},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use tokio::{sync::mpsc as async_mpsc, task::JoinHandle};
use tungstenite::{Message, WebSocket, protocol::WebSocketConfig};

use super::Event;
use crate::{config::Config, providers::spotify::SpotifyProvider};

const DEVICE_NAME: &str = "Pulso";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const ACTIVATION_TIMEOUT: Duration = Duration::from_secs(5);

enum Request {
    Control(Value),
    Stop,
}

pub(super) struct Handle {
    tx: Sender<Request>,
    pub rx: async_mpsc::UnboundedReceiver<Event>,
    task: JoinHandle<()>,
}

impl Handle {
    pub fn spawn(config: Config) -> Self {
        let (tx, requests) = mpsc::channel();
        let (events, rx) = async_mpsc::unbounded_channel();
        let task = tokio::task::spawn_blocking(move || {
            if let Err(error) = run(config, requests, &events) {
                let _ = events.send(Event::Disconnected);
                let _ = events.send(Event::Error(format!("{error:#}")));
            }
        });
        Self { tx, rx, task }
    }

    pub fn command(&self, value: Value) {
        let _ = self.tx.send(Request::Control(value));
    }

    pub async fn stop(self) {
        let _ = self.tx.send(Request::Stop);
        let _ = self.task.await;
    }
}

struct Engine(Child);

impl Drop for Engine {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_some() {
            return;
        }
        // This is the live child owned by Pulso, never a PID read from disk.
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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PairingFailure {
    LoginFailed,
    AccessDenied,
}

impl PairingFailure {
    fn from_line(line: &[u8]) -> Option<Self> {
        let line = std::str::from_utf8(line).ok()?;
        if line.contains("session_access_denied") {
            Some(Self::AccessDenied)
        } else if line.contains("login failed: make sure")
            || line.contains("login failed while API key is configured")
            || line.contains("Auth code grant failed")
        {
            Some(Self::LoginFailed)
        } else {
            None
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::LoginFailed => {
                "Spotify pairing failed. Retry with e or update the Soloist key with Shift+K in Settings (6)."
            }
            Self::AccessDenied => {
                "Spotify refused pairing (session_access_denied). Try a fresh Soloist key with Shift+K in Settings (6)."
            }
        }
    }
}

struct PairingDiagnostics {
    stream: UnixStream,
    line: Vec<u8>,
    truncated: bool,
    reported: Option<PairingFailure>,
}

impl PairingDiagnostics {
    fn capture() -> io::Result<(Self, Stdio, Stdio)> {
        let (reader, writer) = UnixStream::pair()?;
        reader.set_nonblocking(true)?;
        let stderr = Stdio::from(OwnedFd::from(writer.try_clone()?));
        let stdout = Stdio::from(OwnedFd::from(writer));
        Ok((
            Self {
                stream: reader,
                line: Vec::new(),
                truncated: false,
                reported: None,
            },
            stdout,
            stderr,
        ))
    }

    fn poll(&mut self, logged_in: bool, events: &async_mpsc::UnboundedSender<Event>) {
        if logged_in {
            self.reported = None;
        }
        let mut buffer = [0; 4096];
        let mut issue = None;
        // Bound each drain to keep playback responsive even if a child logs heavily.
        for _ in 0..4 {
            let Ok(size) = self.stream.read(&mut buffer) else {
                break;
            };
            if size == 0 {
                break;
            }
            for chunk in buffer[..size].split_inclusive(|byte| *byte == b'\n') {
                if self.line.len() + chunk.len() > buffer.len() {
                    self.truncated = true;
                }
                if !self.truncated {
                    self.line.extend_from_slice(chunk);
                }
                if chunk.ends_with(b"\n") {
                    if !self.truncated && !logged_in {
                        issue = issue.max(PairingFailure::from_line(&self.line));
                    }
                    self.line.clear();
                    self.truncated = false;
                }
            }
        }
        if let Some(issue) = issue
            && self.reported.is_none_or(|previous| issue > previous)
        {
            self.reported = Some(issue);
            let _ = events.send(Event::PairingFailure(issue.message()));
        }
    }
}

fn run(
    config: Config,
    requests: Receiver<Request>,
    events: &async_mpsc::UnboundedSender<Event>,
) -> Result<()> {
    ensure!(
        config.data_dir.join("credentials/api_key").is_file(),
        "Soloist needs an API key. Open Settings (6) and press Shift+K.",
    );
    let provider = SpotifyProvider { config };
    let (mut diagnostics, stdout, stderr) =
        PairingDiagnostics::capture().context("Could not read Soloist diagnostics")?;
    let mut child = Engine(
        provider
            .engine_command(DEVICE_NAME, None, 256, false)?
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .context("Could not start Spotify Soloist. Install Soloist 1.4+ or check its path")?,
    );
    let deadline = Instant::now() + CONNECT_TIMEOUT;

    loop {
        if let Some(status) = child.0.try_wait()? {
            if status.code() == Some(10) {
                bail!(
                    "This Soloist build expired. Install a current build and retry from Settings (6)."
                );
            }
            bail!(
                "Soloist exited ({status}). Close any other Pulso/Soloist instance and check its API key in Settings (6)."
            );
        }
        if let Ok(socket) = connect(&provider.config, child.0.id()) {
            return serve(socket, requests, events, &mut diagnostics);
        }
        ensure!(
            Instant::now() < deadline,
            "Soloist did not open its local control connection. Retry with e in Settings (6)."
        );
        match requests.recv_timeout(Duration::from_millis(100)) {
            Ok(Request::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            _ => {}
        }
    }
}

fn connect(config: &Config, child_id: u32) -> Result<WebSocket<TcpStream>> {
    let owner: u32 = fs::read_to_string(config.data_dir.join("soloist.pid"))?
        .trim()
        .parse()?;
    ensure!(
        owner == child_id,
        "Soloist endpoint belongs to a different process"
    );
    let host: IpAddr = fs::read_to_string(config.data_dir.join("ws.addr"))?
        .trim()
        .parse()?;
    ensure!(host.is_loopback(), "Soloist endpoint must be loopback");
    let port: u16 = fs::read_to_string(config.data_dir.join("ws.port"))?
        .trim()
        .parse()?;
    let addr = SocketAddr::new(host, port);
    let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(250))?;
    stream.set_read_timeout(Some(Duration::from_millis(80)))?;
    stream.set_write_timeout(Some(Duration::from_millis(300)))?;
    let settings = WebSocketConfig::default().max_message_size(Some(2_000_000));
    let (ws, _) =
        tungstenite::client::client_with_config(format!("ws://{addr}"), stream, Some(settings))?;
    Ok(ws)
}

fn send(ws: &mut WebSocket<TcpStream>, mut command: Value) -> Result<()> {
    command["type"] = json!("command");
    // These are Pulso-side metadata, not part of the Soloist protocol.
    if let Some(fields) = command.as_object_mut() {
        fields.remove("collection");
        fields.remove("title");
        fields.remove("duration_ms");
    }
    ws.send(Message::Text(command.to_string().into()))
        .context("Could not send a command to Soloist")
}

fn serve(
    mut ws: WebSocket<TcpStream>,
    requests: Receiver<Request>,
    events: &async_mpsc::UnboundedSender<Event>,
    diagnostics: &mut PairingDiagnostics,
) -> Result<()> {
    let mut logged_in = false;
    let mut active = false;
    let mut pending_play: Option<(Value, Instant)> = None;
    let mut last_auth_query = Instant::now();
    loop {
        diagnostics.poll(logged_in, events);
        loop {
            match requests.try_recv() {
                Ok(Request::Stop) | Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                Err(mpsc::TryRecvError::Empty) => break,
                Ok(Request::Control(command)) if logged_in => {
                    if command["command"] == "play" && !active {
                        if pending_play.is_none() {
                            send(&mut ws, json!({"command":"activate"}))?;
                        }
                        pending_play = Some((command, Instant::now() + ACTIVATION_TIMEOUT));
                    } else {
                        if command["command"] == "pause" {
                            pending_play = None;
                        }
                        send(&mut ws, command)?;
                    }
                }
                Ok(Request::Control(_)) => {}
            }
        }
        if let Some((_, deadline)) = pending_play.as_ref() {
            if active {
                if let Some((command, _)) = pending_play.take() {
                    send(&mut ws, command)?;
                }
            } else if Instant::now() >= *deadline {
                pending_play = None;
                let _ = events.send(Event::Error(
                    "Soloist could not become the active Spotify device. Retry the track.".into(),
                ));
            } else if last_auth_query.elapsed() >= Duration::from_millis(500) {
                last_auth_query = Instant::now();
                send(&mut ws, json!({"command":"get_auth_state"}))?;
            }
        }

        let message = match ws.read() {
            Ok(Message::Text(text)) => text,
            Ok(Message::Close(_)) => {
                bail!("Soloist closed its local connection. Retry with e in Settings (6).")
            }
            Ok(_) => continue,
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(error) => {
                return Err(error)
                    .context("Soloist audio disconnected. Retry with e in Settings (6)");
            }
        };
        let Ok(value) = serde_json::from_str::<Value>(&message) else {
            continue;
        };
        match value["type"].as_str().unwrap_or_default() {
            "auth_state" => {
                let was_logged_in = logged_in;
                logged_in = value["logged_in"].as_bool().unwrap_or(false);
                active = value["is_active"].as_bool().unwrap_or(false);
                if logged_in && !was_logged_in {
                    send(&mut ws, json!({"command":"get_state"}))?;
                    send(&mut ws, json!({"command":"get_queue","limit":50}))?;
                }
                if !logged_in {
                    pending_play = None;
                }
            }
            "playback_state" | "device_changed" => {
                if let Some(is_active) = value["is_active"].as_bool() {
                    active = is_active;
                }
            }
            "track_changed" | "playback_changed" | "volume_changed" | "options_changed"
            | "context_changed"
                if logged_in =>
            {
                send(&mut ws, json!({"command":"get_state"}))?;
            }
            "error" => {
                pending_play = None;
                let message = value["message"]
                    .as_str()
                    .map(crate::catalog::clean)
                    .unwrap_or_else(|| "Soloist rejected the command.".into());
                let _ = events.send(Event::Error(message));
                continue;
            }
            _ => {}
        }
        if matches!(
            value["type"].as_str(),
            Some("auth_state" | "playback_state" | "queue_changed" | "position_sync")
        ) && events.send(Event::Message(value)).is_err()
        {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn pairing_diagnostics_report_the_primary_failure_once() {
        let (reader, mut writer) = UnixStream::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        let mut diagnostics = PairingDiagnostics {
            stream: reader,
            line: Vec::new(),
            truncated: false,
            reported: None,
        };
        let (events, mut rx) = async_mpsc::unbounded_channel();

        writer
            .write_all(b"private account details\nAuth code grant failed, error: session_ac")
            .unwrap();
        diagnostics.poll(false, &events);
        assert!(rx.try_recv().is_err());
        writer
            .write_all(b"cess_denied\nlogin failed: make sure the API key is valid\n")
            .unwrap();
        diagnostics.poll(false, &events);
        assert!(matches!(rx.try_recv(),
            Ok(Event::PairingFailure(message)) if message == PairingFailure::AccessDenied.message()
        ));
        assert!(rx.try_recv().is_err());

        writer
            .write_all(b"Auth code grant failed, error: session_auth_info_not_found\n")
            .unwrap();
        diagnostics.poll(false, &events);
        assert!(rx.try_recv().is_err());
        writer
            .write_all(b"Auth code grant failed, error: session_access_denied\n")
            .unwrap();
        diagnostics.poll(true, &events);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn waits_for_activation_and_dispatches_transport_commands() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (ready, seen_ready) = mpsc::channel();
        let (playing, seen_play) = mpsc::channel();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let publish = |socket: &mut WebSocket<TcpStream>, message: Value| {
                socket
                    .send(Message::Text(message.to_string().into()))
                    .unwrap();
            };
            let next = |socket: &mut WebSocket<TcpStream>| -> Value {
                serde_json::from_str(&socket.read().unwrap().into_text().unwrap()).unwrap()
            };
            publish(
                &mut socket,
                json!({"type":"auth_state","logged_in":true,"is_active":false}),
            );
            assert_eq!(next(&mut socket)["command"], "get_state");
            assert_eq!(next(&mut socket)["command"], "get_queue");
            ready.send(()).unwrap();
            assert_eq!(next(&mut socket)["command"], "activate");
            publish(
                &mut socket,
                json!({"type":"device_changed","is_active":true}),
            );
            assert_eq!(
                next(&mut socket),
                json!({"type":"command","command":"play","uri":"spotify:track:example"})
            );
            playing.send(()).unwrap();
            for want in [
                json!({"type":"command","command":"skip_next"}),
                json!({"type":"command","command":"skip_prev"}),
                json!({"type":"command","command":"seek","position_ms":1200}),
                json!({"type":"command","command":"set_shuffle","enabled":true}),
                json!({"type":"command","command":"set_repeat_context","enabled":false}),
                json!({"type":"command","command":"set_repeat_track","enabled":true}),
            ] {
                assert_eq!(next(&mut socket), want);
            }
        });
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        let (socket, _) = tungstenite::client::client(format!("ws://{addr}"), stream).unwrap();
        let (tx, requests) = mpsc::channel();
        let (events, mut rx) = async_mpsc::unbounded_channel();
        let (mut diagnostics, _stdout, _stderr) = PairingDiagnostics::capture().unwrap();
        let task = thread::spawn(move || serve(socket, requests, &events, &mut diagnostics));
        seen_ready.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(rx.blocking_recv(), Some(Event::Message(v)) if v["logged_in"] == true));
        tx.send(Request::Control(json!({"command":"play","uri":"spotify:track:example","collection":"spotify:album:example"}))).unwrap();
        seen_play.recv_timeout(Duration::from_secs(2)).unwrap();
        for command in [
            json!({"command":"skip_next"}),
            json!({"command":"skip_prev"}),
            json!({"command":"seek","position_ms":1200}),
            json!({"command":"set_shuffle","enabled":true}),
            json!({"command":"set_repeat_context","enabled":false}),
            json!({"command":"set_repeat_track","enabled":true}),
        ] {
            tx.send(Request::Control(command)).unwrap();
        }
        server.join().unwrap();
        drop(tx);
        let _ = task.join().unwrap();
    }
}
