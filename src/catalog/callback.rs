use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    str,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use url::Url;

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const HEADER_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_CONNECTIONS: usize = 8;
const MAX_HEADER_BYTES: usize = 16 * 1024;

pub(crate) struct CallbackListener {
    socket: TcpListener,
    host: String,
    redirect: Url,
    expected_state: String,
    deadline: Instant,
    connections: Vec<Connection>,
}

struct Connection {
    stream: TcpStream,
    headers: Vec<u8>,
    deadline: Instant,
}

impl CallbackListener {
    pub(crate) fn bind(redirect_uri: &str, expected_state: &str) -> Result<Self> {
        let mut redirect = Url::parse(redirect_uri)?;
        ensure!(
            redirect.scheme() == "http"
                && redirect.host_str() == Some("127.0.0.1")
                && redirect.username().is_empty()
                && redirect.password().is_none()
                && matches!(redirect.path(), "/callback" | "/login")
                && redirect.query().is_none()
                && redirect.fragment().is_none(),
            "Invalid local Spotify redirect URI"
        );
        let port = redirect.port().context("Missing Spotify callback port")?;
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).with_context(|| {
            format!("Could not open 127.0.0.1:{port} for sign-in. Close any other sign-in using that port and retry")
        })?;
        socket.set_nonblocking(true)?;
        let address = socket.local_addr()?;
        // Tests request an OS-assigned port; production uses the registered redirect.
        redirect.set_port(Some(address.port())).expect("HTTP port");
        Ok(Self {
            socket,
            host: address.to_string(),
            redirect,
            expected_state: expected_state.to_owned(),
            deadline: Instant::now() + SIGN_IN_TIMEOUT,
            connections: Vec::new(),
        })
    }

    pub(crate) fn poll(&mut self) -> Result<Option<String>> {
        let now = Instant::now();
        ensure!(
            now < self.deadline,
            "Spotify sign-in timed out. Start sign-in again in Pulso."
        );
        self.connections.retain(|c| now < c.deadline);
        while self.connections.len() < MAX_CONNECTIONS {
            match self.socket.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(true)?;
                    self.connections.push(Connection {
                        stream,
                        headers: Vec::new(),
                        deadline: now + HEADER_TIMEOUT,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error).context("Could not receive the Spotify redirect"),
            }
        }

        let mut callback = None;
        self.connections.retain_mut(|c| {
            let mut chunk = [0; 4096];
            match c.stream.read(&mut chunk) {
                Ok(0) => return false,
                Ok(count) => c.headers.extend_from_slice(&chunk[..count]),
                Err(error) => return error.kind() == io::ErrorKind::WouldBlock,
            }
            if c.headers.len() > MAX_HEADER_BYTES {
                return false;
            }
            let Some(end) = c.headers.windows(4).position(|w| w == b"\r\n\r\n") else {
                return true;
            };
            let url = parse_callback(&c.headers[..end], &self.redirect, &self.host, &self.expected_state);
            if let Some(url) = url {
                respond(&mut c.stream, "200 OK", "Pulso received Spotify's response. You can close this tab and return to your terminal to see the sign-in result.");
                callback.get_or_insert(url);
            } else {
                respond(&mut c.stream, "400 Bad Request", "This request does not match the current Pulso sign-in. Return to your terminal.");
            }
            false
        });
        Ok(callback)
    }
}

fn parse_callback(headers: &[u8], redirect: &Url, host: &str, state: &str) -> Option<String> {
    let mut lines = str::from_utf8(headers).ok()?.split("\r\n");
    let mut parts = lines.next()?.split(' ');
    if parts.next()? != "GET" {
        return None;
    }
    let (path, query) = parts.next()?.split_once('?')?;
    if path != redirect.path()
        || query.contains('#')
        || !matches!(parts.next()?, "HTTP/1.0" | "HTTP/1.1")
        || parts.next().is_some()
    {
        return None;
    }
    let mut found_host = false;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("Host") {
            if found_host || value.trim() != host {
                return None;
            }
            found_host = true;
        }
    }
    if !found_host {
        return None;
    }
    let mut url = redirect.clone();
    url.set_query(Some(query));
    let mut states = url.query_pairs().filter(|(k, _)| k == "state");
    let mut outcomes = url
        .query_pairs()
        .filter(|(k, _)| k == "code" || k == "error");
    if states.next()?.1 != state
        || states.next().is_some()
        || outcomes.next()?.1.is_empty()
        || outcomes.next().is_some()
    {
        return None;
    }
    Some(url.into())
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\r\n{body}",
        body.len()
    );
    // The browser may already have closed the tab. A received callback is still usable.
    let _ = stream.write_all(response.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Polls until the listener has answered every open connection or returned a callback.
    /// One poll is not enough on macOS, where request bytes can arrive just after accept.
    fn poll_until_answered(listener: &mut CallbackListener) -> Option<String> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(url) = listener.poll().unwrap() {
                return Some(url);
            }
            if listener.connections.is_empty() || Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn receive(stream: &mut TcpStream) -> String {
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn reads_fragmented_redirect_alongside_browser_preconnect() {
        let mut listener =
            CallbackListener::bind("http://127.0.0.1:0/callback", "flow-state").unwrap();
        let addr = listener.socket.local_addr().unwrap();
        let _idle = TcpStream::connect(addr).unwrap();
        let mut browser = TcpStream::connect(addr).unwrap();
        write!(
            browser,
            "GET /callback?code=private-code&state=flow-state HTTP/1.1\r\nHost: {addr}\r\n"
        )
        .unwrap();
        assert!(listener.poll().unwrap().is_none());
        browser.write_all(b"\r\n").unwrap();
        let url = poll_until_answered(&mut listener).expect("callback");
        assert_eq!(
            url,
            format!("http://{addr}/callback?code=private-code&state=flow-state")
        );
        let response = receive(&mut browser);
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        assert!(response.contains("Cache-Control: no-store"));
        assert!(!response.contains("private-code") && !response.contains("flow-state"));
    }

    #[test]
    fn unrelated_requests_leave_sign_in_pending_and_denial_reaches_the_terminal() {
        let mut listener =
            CallbackListener::bind("http://127.0.0.1:0/callback", "correct").unwrap();
        let addr = listener.socket.local_addr().unwrap();
        for (target, host) in [
            ("/favicon.ico", addr.to_string()),
            ("/callback?code=x&state=incorrect", addr.to_string()),
            ("/callback?code=x&state=correct", "localhost".to_owned()),
            (
                "/callback?code=x&state=correct&state=correct",
                addr.to_string(),
            ),
            (
                "/callback?code=x&error=declined&state=correct",
                addr.to_string(),
            ),
        ] {
            let mut browser = TcpStream::connect(addr).unwrap();
            write!(browser, "GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
            assert!(poll_until_answered(&mut listener).is_none());
            assert!(receive(&mut browser).starts_with("HTTP/1.1 400"));
        }
        let mut browser = TcpStream::connect(addr).unwrap();
        write!(
            browser,
            "GET /callback?error=access_denied&state=correct HTTP/1.1\r\nHost: {addr}\r\n\r\n"
        )
        .unwrap();
        assert!(
            poll_until_answered(&mut listener)
                .expect("callback")
                .contains("error=access_denied")
        );
        assert!(receive(&mut browser).contains("return to your terminal"));
    }
}
