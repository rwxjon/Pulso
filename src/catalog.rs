mod callback;

use std::{
    fs,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{Rng, distributions::Alphanumeric};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

use crate::config::private_json;

pub const REDIRECT_URI: &str = "http://127.0.0.1:8898/callback";
const AUDIO_REDIRECT_URI: &str = "http://127.0.0.1:5588/login";
const SCOPES: &str =
    "user-library-read playlist-read-private playlist-read-collaborative user-read-recently-played";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaItem {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub kind: String,
    pub duration_ms: u64,
    pub album_link: Option<MediaLink>,
    pub artist_link: Option<MediaLink>,
    pub cover_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaLink {
    pub uri: String,
    pub title: String,
}

impl MediaLink {
    fn new(uri: &Value, title: &Value, kind: &str) -> Option<Self> {
        let uri = uri.as_str()?;
        let (actual_kind, _) = spotify_identity(uri)?;
        (kind == actual_kind).then(|| Self {
            uri: uri.to_owned(),
            title: title
                .as_str()
                .map(clean)
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| kind.to_owned()),
        })
    }

    pub fn to_item(&self, kind: &str) -> MediaItem {
        MediaItem {
            uri: self.uri.clone(),
            title: self.title.clone(),
            kind: kind.to_owned(),
            ..MediaItem::default()
        }
    }
}

fn spotify_identity(uri: &str) -> Option<(&str, &str)> {
    let (kind, id) = uri.strip_prefix("spotify:")?.split_once(':')?;
    (id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())).then_some((kind, id))
}

impl MediaItem {
    pub fn from_api(value: &Value) -> Option<Self> {
        if value.is_null() {
            return None;
        }
        // Playlist entries wrap the media in `item` (or the older `track`). Only an object
        // is a wrapper: track objects themselves carry `"track": true` and `"episode": false`.
        let wrapped = |key| value.get(key).filter(|inner: &&Value| inner.is_object());
        if let Some(inner) = wrapped("item").or_else(|| wrapped("track")) {
            return Self::from_api(inner);
        }
        let uri = value.get("uri")?.as_str()?.to_owned();
        let kind = uri.split(':').nth(1)?.to_owned();
        if !matches!(
            kind.as_str(),
            "track" | "episode" | "album" | "playlist" | "artist"
        ) {
            return None;
        }
        let artist = value["artists"]
            .as_array()
            .map(|artists| {
                artists
                    .iter()
                    .filter_map(|a| a["name"].as_str())
                    .map(clean)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_else(|| {
                value["owner"]["display_name"]
                    .as_str()
                    .map(clean)
                    .unwrap_or_default()
            });
        Some(Self {
            uri,
            title: text(value, "name"),
            artist,
            album: text(&value["album"], "name"),
            kind,
            duration_ms: value["duration_ms"].as_u64().unwrap_or(0),
            album_link: MediaLink::new(&value["album"]["uri"], &value["album"]["name"], "album"),
            artist_link: value["artists"].as_array().and_then(|artists| {
                artists
                    .iter()
                    .find_map(|artist| MediaLink::new(&artist["uri"], &artist["name"], "artist"))
            }),
            cover_url: cover_url(&value["album"]["images"]).or_else(|| cover_url(&value["images"])),
        })
    }

    pub fn from_engine(value: &Value) -> Self {
        let d = &value["decorations"];
        let link = |entity: &Value, kind| {
            MediaLink::new(
                &entity["uri"],
                &entity["decorations"]["identity"]["name"],
                kind,
            )
        };
        Self {
            uri: text(value, "uri"),
            title: text(&d["identity"], "name"),
            artist: d["creators"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .map(|v| text(&v["entity"]["decorations"]["identity"], "name"))
                        .filter(|v| !v.is_empty())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default(),
            album: text(&d["parent"]["entity"]["decorations"]["identity"], "name"),
            kind: text(value, "entity_type"),
            duration_ms: d["playback"]["duration_ms"].as_u64().unwrap_or(0),
            album_link: link(&d["parent"]["entity"], "album"),
            artist_link: d["creators"].as_array().and_then(|creators| {
                creators
                    .iter()
                    .find_map(|creator| link(&creator["entity"], "artist"))
            }),
            cover_url: cover_url(&d["visual_identity"]["cover"]).or_else(|| {
                cover_url(&d["parent"]["entity"]["decorations"]["visual_identity"]["cover"])
            }),
        }
    }

    pub fn browse_url(&self) -> Option<String> {
        let (kind, id) = spotify_identity(&self.uri)?;
        match kind {
            "album" => Some(format!(
                "https://api.spotify.com/v1/albums/{id}/tracks?limit=50"
            )),
            "playlist" => Some(format!(
                "https://api.spotify.com/v1/playlists/{id}/items?limit=50&additional_types=track,episode"
            )),
            "artist" => Some(format!(
                "https://api.spotify.com/v1/artists/{id}/albums?limit=50"
            )),
            _ => None,
        }
    }

    pub fn share_url(&self) -> Option<String> {
        let (kind, id) = spotify_identity(&self.uri)?;
        matches!(kind, "track" | "episode" | "album" | "artist" | "playlist")
            .then(|| format!("https://open.spotify.com/{kind}/{id}"))
    }
}

fn cover_url(covers: &Value) -> Option<String> {
    let covers = covers.as_array()?;
    covers
        .iter()
        .filter_map(|cover| {
            let url = cover["url"].as_str().filter(|url| !url.is_empty())?;
            let weight = match cover["size"].as_str() {
                Some("large") => 0,
                Some("xlarge") => 250,
                Some("default") => 340,
                Some("small") => 580,
                _ => cover["width"]
                    .as_u64()
                    .map_or(640, |width| width.abs_diff(640)),
            };
            Some((weight, url))
        })
        .min_by_key(|(weight, _)| *weight)
        .map(|(_, url)| url.to_owned())
}

pub struct Page {
    pub items: Vec<MediaItem>,
    pub next: Option<String>,
}

pub fn clean(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).collect()
}
fn text(value: &Value, key: &str) -> String {
    value[key].as_str().map(clean).unwrap_or_default()
}

pub fn search_url(query: &str, kind: &str) -> Result<String> {
    ensure!(
        matches!(kind, "track" | "album" | "artist" | "playlist"),
        "Unsupported search type"
    );
    let mut url = Url::parse("https://api.spotify.com/v1/search")?;
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("type", kind)
        .append_pair("limit", "10");
    Ok(url.into())
}

fn parse_page(value: &Value) -> Result<Page> {
    let page = ["items", "tracks", "albums", "artists", "playlists"]
        .iter()
        .find_map(|key| value.get(key).filter(|v| v["items"].is_array()))
        .unwrap_or(value);
    Ok(Page {
        items: page["items"]
            .as_array()
            .context("Spotify's response did not contain a list of items")?
            .iter()
            .filter_map(MediaItem::from_api)
            .collect(),
        next: page["next"].as_str().map(str::to_owned),
    })
}

#[derive(Serialize, Deserialize)]
struct Token {
    client_id: String,
    access_token: String,
    refresh_token: String,
    expires_at: u64,
}

#[derive(Serialize, Deserialize)]
struct ClientSettings {
    client_id: String,
}

pub struct AuthFlow {
    client_id: String,
    verifier: String,
    state: String,
    redirect: &'static str,
    pub url: String,
}

pub struct BrowserSignIn {
    pub flow: AuthFlow,
    listener: callback::CallbackListener,
}

impl BrowserSignIn {
    pub fn start(client_id: &str) -> Result<Self> {
        Self::from_flow(AuthFlow::new(client_id)?)
    }

    #[cfg(librespot_engine)]
    pub fn start_audio() -> Result<Self> {
        let client_id = librespot_core::SessionConfig::default().client_id;
        Self::from_flow(AuthFlow::with_redirect(
            &client_id,
            AUDIO_REDIRECT_URI,
            "streaming",
        )?)
    }

    #[cfg(not(librespot_engine))]
    pub fn start_audio() -> Result<Self> {
        anyhow::bail!("This build uses Soloist for Spotify audio. Open Services to connect.")
    }

    fn from_flow(flow: AuthFlow) -> Result<Self> {
        let listener = callback::CallbackListener::bind(flow.redirect, &flow.state)?;
        Ok(Self { flow, listener })
    }

    pub fn poll(&mut self) -> Result<Option<String>> {
        self.listener.poll()
    }
}

impl AuthFlow {
    pub fn new(client_id: &str) -> Result<Self> {
        Self::with_redirect(client_id, REDIRECT_URI, SCOPES)
    }

    fn with_redirect(client_id: &str, redirect: &'static str, scopes: &str) -> Result<Self> {
        ensure!(
            client_id.len() == 32 && client_id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Client ID must be the 32-character ID from your Spotify app"
        );
        let random = |len| {
            rand::thread_rng()
                .sample_iter(&Alphanumeric)
                .take(len)
                .map(char::from)
                .collect::<String>()
        };
        let verifier = random(64);
        let state = random(32);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut url = Url::parse("https://accounts.spotify.com/authorize")?;
        url.query_pairs_mut()
            .append_pair("client_id", client_id)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", redirect)
            .append_pair("scope", scopes)
            .append_pair("state", &state)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge);
        Ok(Self {
            client_id: client_id.to_owned(),
            verifier,
            state,
            redirect,
            url: url.into(),
        })
    }

    pub fn is_audio(&self) -> bool {
        self.redirect == AUDIO_REDIRECT_URI
    }

    fn code(&self, callback: &str) -> Result<String> {
        let url = Url::parse(callback.trim())
            .context("Paste the full callback URL from the browser address bar")?;
        let base = Url::parse(self.redirect)?;
        ensure!(
            url.scheme() == base.scheme()
                && url.host_str() == base.host_str()
                && url.port() == base.port()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
                && url.path() == base.path(),
            "The callback URL does not match the registered redirect URI"
        );
        let pairs = url.query_pairs().collect::<Vec<_>>();
        let state = pairs
            .iter()
            .filter(|(k, _)| k == "state")
            .collect::<Vec<_>>();
        ensure!(
            state.len() == 1 && state[0].1 == self.state,
            "OAuth state does not match; start sign-in again"
        );
        if pairs.iter().any(|(k, _)| k == "error") {
            bail!("Spotify authorization was declined; sign in again when ready");
        }
        let codes = pairs
            .iter()
            .filter(|(k, _)| k == "code")
            .collect::<Vec<_>>();
        ensure!(
            codes.len() == 1 && !codes[0].1.is_empty(),
            "The callback URL has no authorization code"
        );
        Ok(codes[0].1.to_string())
    }
}

pub struct Catalog {
    agent: ureq::Agent,
    token_endpoint: String,
    state_dir: PathBuf,
    token: Option<Token>,
    pub client_id: String,
    retry_after: u64,
}

impl Catalog {
    pub fn new(state_dir: PathBuf, client_id: Option<String>) -> Self {
        let settings = fs::read(state_dir.join("web-client.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<ClientSettings>(&b).ok());
        let token = fs::read(state_dir.join("web-token.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Token>(&b).ok());
        let client_id = client_id
            .or_else(|| settings.map(|s| s.client_id))
            .or_else(|| token.as_ref().map(|t| t.client_id.clone()))
            .unwrap_or_default();
        let token = token.filter(|t| t.client_id == client_id);
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(8)))
            .http_status_as_error(false)
            .max_redirects(0)
            .build()
            .into();
        Self {
            agent,
            token_endpoint: "https://accounts.spotify.com/api/token".into(),
            state_dir,
            token,
            client_id,
            retry_after: 0,
        }
    }

    pub fn signed_in(&self) -> bool {
        self.token.is_some()
    }

    pub fn complete_auth(&mut self, flow: AuthFlow, callback: &str) -> Result<()> {
        ensure!(!flow.is_audio(), "Expected a Spotify catalog authorization");
        let value = self.exchange_code(&flow, callback)?;
        let token = parse_token(&value, &flow.client_id, None)?;
        private_json(
            &self.state_dir.join("web-client.json"),
            &ClientSettings {
                client_id: flow.client_id.clone(),
            },
        )?;
        private_json(&self.state_dir.join("web-token.json"), &token)?;
        self.client_id = flow.client_id;
        self.token = Some(token);
        Ok(())
    }

    pub fn complete_audio_auth(&self, flow: AuthFlow, callback: &str) -> Result<String> {
        ensure!(flow.is_audio(), "Expected a Spotify audio authorization");
        let value = self.exchange_code(&flow, callback)?;
        value["access_token"]
            .as_str()
            .filter(|token| !token.is_empty())
            .map(str::to_owned)
            .context("Spotify did not return an audio access token")
    }

    fn exchange_code(&self, flow: &AuthFlow, callback: &str) -> Result<Value> {
        let code = flow.code(callback)?;
        self.token_request(&[
            ("client_id", &flow.client_id),
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", flow.redirect),
            ("code_verifier", &flow.verifier),
        ])
    }

    pub fn fetch(&mut self, url: &str) -> Result<Page> {
        let url = validate_api_url(url)?;
        ensure!(
            epoch() >= self.retry_after,
            "Spotify rate limit: wait {} seconds before retrying",
            self.retry_after.saturating_sub(epoch())
        );
        self.refresh(false)?;
        for attempt in 0..2 {
            let token = self.token.as_ref().context(
                "Connect your Spotify account to search and browse your library (Ctrl+L)",
            )?;
            let mut response = self
                .agent
                .get(url.as_str())
                .header("Authorization", format!("Bearer {}", token.access_token))
                .call()
                .context("Could not reach Spotify; check your connection")?;
            let status = response.status().as_u16();
            if status == 401 && attempt == 0 {
                self.refresh(true)?;
                continue;
            }
            if status == 429 {
                let wait = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(30)
                    .max(1);
                self.retry_after = epoch().saturating_add(wait);
                bail!("Spotify rate limit: wait {wait} seconds before retrying");
            }
            if status == 403 {
                if url.path().starts_with("/v1/playlists/") {
                    bail!(
                        "Spotify only lets apps list the tracks of playlists you own or collaborate on. Go back with Backspace and press m on the playlist to play it from the start."
                    );
                }
                bail!(
                    "Spotify denied catalog access (HTTP 403). Reconnect with Ctrl+L and check your developer app's allowed users."
                );
            }
            ensure!(
                status != 401,
                "Spotify session expired; reconnect with Ctrl+L"
            );
            ensure!(
                (200..300).contains(&status),
                "Spotify API returned HTTP {status}"
            );
            let value: Value = response
                .body_mut()
                .read_json()
                .context("Spotify returned an invalid response")?;
            return parse_page(&value);
        }
        bail!("Spotify authentication failed; reconnect with Ctrl+L")
    }

    fn refresh(&mut self, force: bool) -> Result<()> {
        let old = self
            .token
            .as_ref()
            .context("Connect Spotify to search and browse your library (Ctrl+L)")?;
        if !force && old.expires_at > epoch().saturating_add(60) {
            return Ok(());
        }
        let value = self.token_request(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &old.refresh_token),
            ("client_id", &old.client_id),
        ])?;
        let token = parse_token(&value, &old.client_id, Some(&old.refresh_token))?;
        private_json(&self.state_dir.join("web-token.json"), &token)?;
        self.token = Some(token);
        Ok(())
    }

    fn token_request(&self, form: &[(&str, &str)]) -> Result<Value> {
        let mut response = self
            .agent
            .post(&self.token_endpoint)
            .send_form(form.iter().copied())
            .context("Could not reach Spotify sign-in")?;
        let status = response.status().as_u16();
        ensure!(
            (200..300).contains(&status),
            "Spotify sign-in returned HTTP {status}; check the Client ID and exact redirect URI, then sign in again"
        );
        response
            .body_mut()
            .read_json()
            .context("Spotify returned an invalid authentication response")
    }
}

fn parse_token(value: &Value, client_id: &str, old_refresh: Option<&str>) -> Result<Token> {
    let access_token = value["access_token"]
        .as_str()
        .filter(|v| !v.is_empty())
        .context("Spotify did not return an access token")?
        .to_owned();
    let refresh_token = value["refresh_token"]
        .as_str()
        .or(old_refresh)
        .filter(|v| !v.is_empty())
        .context("Spotify did not return a refresh token")?
        .to_owned();
    Ok(Token {
        client_id: client_id.to_owned(),
        access_token,
        refresh_token,
        expires_at: epoch().saturating_add(value["expires_in"].as_u64().unwrap_or(3600)),
    })
}

fn validate_api_url(url: &str) -> Result<Url> {
    let url = Url::parse(url)?;
    ensure!(
        url.scheme() == "https"
            && url.host_str() == Some("api.spotify.com")
            && url.port_or_known_default() == Some(443)
            && url.username().is_empty()
            && url.password().is_none()
            && url.path().starts_with("/v1/"),
        "Refusing an unexpected catalog URL"
    );
    Ok(url)
}

fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn cover_selection_prefers_large_images_and_accepts_small_only_covers() {
        assert_eq!(
            cover_url(&json!([
                {"url": "small", "size": "small"},
                {"url": "default", "size": "default"},
                {"url": "large", "size": "large"},
                {"url": "xlarge", "size": "xlarge"}
            ]))
            .as_deref(),
            Some("large")
        );
        assert_eq!(
            cover_url(&json!([
                {"url": "small", "width": 64},
                {"url": "medium", "width": 300},
                {"url": "large", "width": 640}
            ]))
            .as_deref(),
            Some("large")
        );
        assert_eq!(
            cover_url(&json!([{"url": "small", "width": 64}])).as_deref(),
            Some("small")
        );
    }

    #[test]
    fn approved_callback_exchanges_pkce_code_and_restores_session() {
        use std::{
            io::{BufRead, BufReader, Read},
            net::TcpListener,
            thread,
        };
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/api/token", server.local_addr().unwrap());
        let client_id = "0123456789abcdef0123456789abcdef";
        let flow = AuthFlow::new(client_id).unwrap();
        let verifier = flow.verifier.clone();
        let callback = format!("{REDIRECT_URI}?code=test-code&state={}", flow.state);
        let exchange = thread::spawn(move || {
            let (mut socket, _) = server.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("POST /api/token "));
            let mut length = 0;
            loop {
                line.clear();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse::<usize>().unwrap();
                }
            }
            assert!((1..4096).contains(&length));
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let form: std::collections::HashMap<_, _> =
                url::form_urlencoded::parse(&body).into_owned().collect();
            assert_eq!(form["client_id"], client_id);
            assert_eq!(form["grant_type"], "authorization_code");
            assert_eq!(form["code_verifier"], verifier);
            assert_eq!(form["code"], "test-code");
            assert_eq!(form["redirect_uri"], REDIRECT_URI);
            let body =
                r#"{"access_token":"sample","refresh_token":"sample-refresh","expires_in":3600}"#;
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let mut catalog = Catalog::new(dir.path().into(), None);
        catalog.token_endpoint = endpoint;
        catalog.agent = ureq::Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(Duration::from_secs(3)))
            .build()
            .into();
        catalog.complete_auth(flow, &callback).unwrap();
        exchange.join().unwrap();
        let restored = Catalog::new(dir.path().into(), None);
        assert!(restored.signed_in());
        assert_eq!(restored.client_id, client_id);
    }

    #[test]
    fn pkce_callback_requires_exact_origin_state_and_single_code() {
        let flow = AuthFlow::new("0123456789abcdef0123456789abcdef").unwrap();
        assert!(
            flow.code(&format!("{REDIRECT_URI}?code=ok&state={}", flow.state))
                .is_ok()
        );
        assert!(
            flow.code(&format!(
                "http://evil.example/callback?code=ok&state={}",
                flow.state
            ))
            .is_err()
        );
        assert!(
            flow.code(&format!("{REDIRECT_URI}?code=ok&state=wrong"))
                .is_err()
        );
        assert!(
            flow.code(&format!(
                "{REDIRECT_URI}?code=a&code=b&state={}",
                flow.state
            ))
            .is_err()
        );
        let url = Url::parse(&flow.url).unwrap();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(flow.verifier.as_bytes()));
        assert!(
            url.query_pairs()
                .any(|(k, v)| k == "code_challenge" && v == challenge)
        );
    }

    #[test]
    fn audio_and_catalog_authorization_use_separate_redirects() {
        let client_id = "0123456789abcdef0123456789abcdef";
        let flow = AuthFlow::with_redirect(client_id, AUDIO_REDIRECT_URI, "streaming").unwrap();
        let query = format!("?code=sample&state={}", flow.state);
        assert!(flow.code(&format!("{REDIRECT_URI}{query}")).is_err());
        assert_eq!(
            flow.code(&format!("{AUDIO_REDIRECT_URI}{query}")).unwrap(),
            "sample"
        );
        let path = tempfile::tempdir().unwrap();
        let mut catalog = Catalog::new(path.path().into(), Some(client_id.into()));
        assert!(catalog.complete_auth(flow, "").is_err());
        assert!(!path.path().join("web-token.json").exists());
    }

    #[test]
    fn catalog_never_sends_bearer_tokens_to_other_origins() {
        assert!(validate_api_url("https://api.spotify.com/v1/me/tracks").is_ok());
        for url in [
            "http://api.spotify.com/v1/me",
            "https://evil.example/v1/me",
            "https://api.spotify.com:444/v1/me",
            "https://user@api.spotify.com/v1/me",
        ] {
            assert!(validate_api_url(url).is_err());
        }
    }

    #[test]
    fn pages_accept_wrapped_tracks_and_skip_nulls() {
        let value = serde_json::json!({"items":[null,{"track":{"uri":"spotify:track:example","name":"Song","artists":[{"name":"Artist"}],"duration_ms":123}}],"next":null});
        let page = parse_page(&value).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].artist, "Artist");
        assert_eq!(page.items[0].duration_ms, 123);
    }

    #[test]
    fn playlist_items_use_the_current_field_and_keep_pagination() {
        let value = serde_json::json!({
            "items": [
                {"track": null, "item": {"uri": "spotify:track:example", "name": "New track"}},
                {"item": null, "track": {"uri": "spotify:track:older", "name": "Legacy track"}},
                {"track": {"uri": "spotify:track:wrong", "name": "Old copy"},
                 "item": {"uri": "spotify:episode:example", "name": "An episode"}},
                {"item": null, "track": null}
            ],
            "next": "https://api.spotify.com/v1/playlists/example/items?offset=50"
        });
        for body in [&value, &serde_json::json!({"items": &value})] {
            let page = parse_page(body).unwrap();
            let titles: Vec<_> = page.items.iter().map(|item| item.title.as_str()).collect();
            assert_eq!(titles, ["New track", "Legacy track", "An episode"]);
            assert_eq!(page.next.as_deref(), value["next"].as_str());
        }
        assert!(
            parse_page(&serde_json::json!({"items": []}))
                .unwrap()
                .items
                .is_empty()
        );
        assert!(parse_page(&serde_json::json!({"items": {"total": 12}})).is_err());
    }

    #[test]
    fn playlist_tracks_that_flag_themselves_as_tracks_are_kept() {
        // Shape returned by GET /playlists/{id}/items since February 2026.
        let value = serde_json::json!({
            "items": [{
                "added_at": "2026-01-01T00:00:00Z",
                "is_local": false,
                "item": {
                    "uri": "spotify:track:4uLU6hMCjMI75M1A2tKUQC",
                    "name": "Current shape",
                    "type": "track",
                    "track": true,
                    "episode": false,
                    "is_playable": true,
                    "duration_ms": 1000,
                    "artists": [{"name": "Artist"}],
                    "album": {"name": "Album"}
                }
            }, {
                "track": {
                    "uri": "spotify:episode:4uLU6hMCjMI75M1A2tKUQC",
                    "name": "Legacy episode",
                    "type": "episode",
                    "track": false,
                    "episode": true
                }
            }],
            "next": null
        });
        let page = parse_page(&value).unwrap();
        let titles: Vec<_> = page.items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["Current shape", "Legacy episode"]);
        assert_eq!(page.items[0].artist, "Artist");
        assert_eq!(page.items[0].kind, "track");
    }

    #[test]
    fn refreshed_tokens_retain_the_refresh_token_if_not_rotated() {
        let token = parse_token(
            &serde_json::json!({"access_token":"fake","expires_in":3600}),
            "id",
            Some("refresh-only-test"),
        )
        .unwrap();
        assert_eq!(token.refresh_token, "refresh-only-test");
    }

    #[cfg(unix)]
    #[test]
    fn credentials_are_saved_with_private_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("token.json");
        private_json(&path, &serde_json::json!({"fake":"test-only"})).unwrap();
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
