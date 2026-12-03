mod cover;
#[cfg(target_os = "linux")]
mod media;
mod preferences;
#[cfg(test)]
mod screenshots;
mod theme;
mod view;
use theme::Theme;
use view::draw;

use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use crossterm::{
    cursor::{Hide, Show},
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend, layout::Rect, widgets::TableState};
use serde_json::{Value, json};

use crate::{
    catalog::{self, AuthFlow, BrowserSignIn, Catalog, MediaItem, Page},
    cli::SpotifyEngine,
    config::{Config, home_dir},
    local,
    player::{self, Player},
    updates::{self, SoloistBuild},
};

// View IDs are stable indices into NAV; SIDEBAR decides their order and key numbers.
const QUEUE_NAV: usize = 3;
const SETTINGS_NAV: usize = 5;
const LOCAL_NAV: usize = 6;
const SERVICES_NAV: usize = 7;
const NAV: [&str; 8] = [
    "Search",
    "Liked songs",
    "Playlists",
    "Queue",
    "Recently played",
    "Settings",
    "Local files",
    "Services",
];
/// Library views first, then services and settings pinned to the bottom.
const SIDEBAR: &[usize] = &[
    0,
    1,
    2,
    3,
    4,
    #[cfg(target_os = "linux")]
    LOCAL_NAV,
    SERVICES_NAV,
    SETTINGS_NAV,
];

/// Number key that opens a view, as shown in the sidebar.
fn nav_key(nav: usize) -> usize {
    SIDEBAR
        .iter()
        .position(|&view| view == nav)
        .map_or(0, |pos| pos + 1)
}
const TYPES: [(&str, &str); 4] = [
    ("Tracks", "track"),
    ("Albums", "album"),
    ("Artists", "artist"),
    ("Playlists", "playlist"),
];

enum CatalogRequest {
    Fetch {
        id: u64,
        url: String,
        append: bool,
    },
    CompleteAuth {
        flow: AuthFlow,
        callback: String,
    },
    ReadFolder {
        id: u64,
        path: PathBuf,
        remember: bool,
    },
}
enum CatalogEvent {
    Page {
        id: u64,
        page: Page,
        append: bool,
    },
    Folder {
        id: u64,
        path: PathBuf,
        entries: Vec<local::Entry>,
        remember: bool,
    },
    SignedIn,
    AudioAuthorized(String),
    AudioAuthError(String),
    Error {
        id: Option<u64>,
        message: String,
    },
}

fn catalog_worker(mut catalog: Catalog) -> (Sender<CatalogRequest>, Receiver<CatalogEvent>) {
    let (tx, requests) = mpsc::channel();
    let (events, rx) = mpsc::channel();
    thread::spawn(move || {
        for request in requests {
            let (id, result) = match request {
                CatalogRequest::ReadFolder { id, path, remember } => (
                    Some(id),
                    local::read_folder(&path).map(|(path, entries)| CatalogEvent::Folder {
                        id,
                        path,
                        entries,
                        remember,
                    }),
                ),
                CatalogRequest::Fetch { id, url, append } => (
                    Some(id),
                    catalog
                        .fetch(&url)
                        .map(|page| CatalogEvent::Page { id, page, append }),
                ),
                CatalogRequest::CompleteAuth { flow, callback } if flow.is_audio() => {
                    let event = match catalog.complete_audio_auth(flow, &callback) {
                        Ok(token) => CatalogEvent::AudioAuthorized(token),
                        Err(error) => CatalogEvent::AudioAuthError(format!("{error:#}")),
                    };
                    (None, Ok(event))
                }
                CatalogRequest::CompleteAuth { flow, callback } => (
                    None,
                    catalog
                        .complete_auth(flow, &callback)
                        .map(|()| CatalogEvent::SignedIn),
                ),
            };
            match result {
                Ok(event) => {
                    if events.send(event).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    if events
                        .send(CatalogEvent::Error {
                            id,
                            message: format!("{error:#}"),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    });
    (tx, rx)
}

fn open_browser(url: &str) -> Receiver<bool> {
    let url = url.to_owned();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        #[cfg(not(any(target_os = "macos", windows)))]
        let opened = {
            use std::process::{Command, Stdio};
            Command::new("xdg-open")
                .arg(url)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };
        #[cfg(any(target_os = "macos", windows))]
        let opened = open::that_detached(url).is_ok();
        let _ = tx.send(opened);
    });
    rx
}

#[derive(Default)]
struct Input {
    text: String,
}
impl Input {
    fn key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Backspace => {
                self.text.pop();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.text.clear()
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && self.text.len() < 16384 =>
            {
                self.text.push(c)
            }
            _ => {}
        }
    }
    fn paste(&mut self, text: &str) {
        let clean = catalog::clean(text);
        if self.text.len() + clean.len() <= 16384 {
            self.text.push_str(&clean);
        }
    }
}

enum Modal {
    Help,
    Cover,
    Client(Input),
    Callback {
        input: Input,
        sign_in: Box<BrowserSignIn>,
        browser: Receiver<bool>,
    },
    Exchanging,
    SignInError(String),
    AudioSignIn,
    SoloistKey(Input),
    Reference(Input),
    Folder(Input),
    Actions(Box<ItemMenu>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItemAction {
    PlayCollection,
    Album,
    Artist,
    CopyLink,
    Enqueue,
}

impl ItemAction {
    fn label(self) -> &'static str {
        match self {
            Self::PlayCollection => "Play from the start",
            Self::Album => "Open album",
            Self::Artist => "Browse artist albums",
            Self::CopyLink => "Copy Spotify link",
            Self::Enqueue => "Add to queue",
        }
    }
}

struct ItemMenu {
    item: MediaItem,
    actions: Vec<ItemAction>,
    selected: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transport {
    Shuffle,
    Previous,
    Rewind,
    TogglePlay,
    Forward,
    Next,
    Repeat,
}

const TRANSPORT: [Transport; 7] = [
    Transport::Shuffle,
    Transport::Previous,
    Transport::Rewind,
    Transport::TogglePlay,
    Transport::Forward,
    Transport::Next,
    Transport::Repeat,
];

struct Content {
    title: String,
    items: Vec<MediaItem>,
    next: Option<String>,
    source: Option<String>,
    collection: Option<String>,
    load_error: Option<String>,
    selected: usize,
    filter: Option<ListFilter>,
}
impl Default for Content {
    fn default() -> Self {
        Self {
            title: "Search".into(),
            items: Vec::new(),
            next: None,
            source: None,
            collection: None,
            load_error: None,
            selected: 0,
            filter: None,
        }
    }
}

#[derive(Default)]
struct ListFilter {
    input: Input,
    matches: Vec<usize>,
}

impl Content {
    fn visible_len(&self) -> usize {
        self.filter
            .as_ref()
            .map_or(self.items.len(), |filter| filter.matches.len())
    }

    fn source_index(&self, row: usize) -> Option<usize> {
        match &self.filter {
            Some(filter) => filter.matches.get(row).copied(),
            None => (row < self.items.len()).then_some(row),
        }
    }

    fn refresh_filter(&mut self) {
        if let Some(filter) = &mut self.filter {
            let query = filter.input.text.to_lowercase();
            let words: Vec<_> = query.split_whitespace().collect();
            filter.matches = self
                .items
                .iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    let fields =
                        [&item.title, &item.artist, &item.album].map(|text| text.to_lowercase());
                    words
                        .iter()
                        .all(|word| fields.iter().any(|field| field.contains(word)))
                        .then_some(index)
                })
                .collect();
        }
        self.selected = self.selected.min(self.visible_len().saturating_sub(1));
    }
}

struct PlaySelection {
    item: MediaItem,
    collection: Option<String>,
}

struct Playback {
    item: MediaItem,
    playing: bool,
    buffering: bool,
    ended: bool,
    position_ms: u64,
    received: Instant,
    volume: u64,
    shuffle: bool,
    repeat: String,
    logged_in: bool,
    active: bool,
    connected: bool,
}
impl Default for Playback {
    fn default() -> Self {
        Self {
            item: MediaItem::default(),
            playing: false,
            buffering: false,
            ended: false,
            position_ms: 0,
            received: Instant::now(),
            volume: 0,
            shuffle: false,
            repeat: "off".into(),
            logged_in: false,
            active: false,
            connected: false,
        }
    }
}
impl Playback {
    fn position(&self) -> u64 {
        let elapsed = if self.playing {
            self.received.elapsed().as_millis() as u64
        } else {
            0
        };
        let position = self.position_ms.saturating_add(elapsed);
        if self.item.duration_ms == 0 {
            position
        } else {
            position.min(self.item.duration_ms)
        }
    }
    fn event(&mut self, value: &Value) {
        match value["type"].as_str().unwrap_or_default() {
            "auth_state" => {
                self.connected = true;
                self.logged_in = value["logged_in"].as_bool().unwrap_or(false);
                self.active = value["is_active"].as_bool().unwrap_or(false);
            }
            "playback_state" => {
                let mut item = MediaItem::from_engine(&value["item"]);
                if !item.uri.is_empty() && item.uri == self.item.uri {
                    item.cover_url = item.cover_url.or_else(|| self.item.cover_url.take());
                    item.album_link = item.album_link.or_else(|| self.item.album_link.take());
                    item.artist_link = item.artist_link.or_else(|| self.item.artist_link.take());
                }
                self.item = item;
                self.playing = value["status"] == "playing";
                self.buffering = matches!(value["status"].as_str(), Some("loading" | "buffering"));
                self.position_ms = value["position"]["position_ms"].as_u64().unwrap_or(0);
                self.received = Instant::now();
                self.volume = value["volume"].as_u64().unwrap_or(0).min(100);
                self.active = value["is_active"].as_bool().unwrap_or(false);
                self.shuffle = value["options"]["shuffle"].as_bool().unwrap_or(false);
                self.repeat = value["options"]["repeat"]
                    .as_str()
                    .unwrap_or("off")
                    .to_owned();
            }
            "position_sync" => {
                self.position_ms = value["position"]["position_ms"]
                    .as_u64()
                    .unwrap_or(self.position_ms);
                self.received = Instant::now();
            }
            _ => {}
        }
    }
}

struct App {
    nav: usize,
    nav_cursor: usize,
    sidebar_focus: bool,
    content: Content,
    history: Vec<(usize, Content)>,
    search: Input,
    search_edit: bool,
    filter_edit: bool,
    search_type: usize,
    table: TableState,
    modal: Option<Modal>,
    playback: Playback,
    cover_image: Option<image::RgbImage>,
    cover_loading: bool,
    cover_display: cover::Display,
    queue: Vec<MediaItem>,
    client_id: String,
    signed_in: bool,
    streaming_authorized: bool,
    spotify_engine: SpotifyEngine,
    pending_play: Option<PlaySelection>,
    audio_error: Option<String>,
    pairing_error: Option<&'static str>,
    track_error: Option<&'static str>,
    local_folder: PathBuf,
    local_entries: Vec<local::Entry>,
    local_active: bool,
    local_id: u64,
    local_volume: u64,
    local_format: String,
    /// Installed Soloist build and days until it expires, when known.
    soloist_build: Option<SoloistBuild>,
    /// A newer Pulso release tag, when the update check found one.
    new_version: Option<String>,
    theme: Theme,
    show_waveform: bool,
    preference_writer: Option<preferences::Writer>,
    waveform_drawn: bool,
    waveform: local::Waveform,
    loading: bool,
    request_id: u64,
    message: String,
    error: bool,
    catalog_tx: Sender<CatalogRequest>,
    player: Player,
    list_rect: Rect,
    sidebar_rect: Rect,
    /// View shown on each sidebar row, as last drawn (None for spacing and rules).
    sidebar_rows: Vec<Option<usize>>,
    sidebar_offset: usize,
    setup_button: Rect,
    transport_buttons: [Rect; TRANSPORT.len()],
    seek_bar: Rect,
}

impl App {
    fn new(
        player: Player,
        catalog_tx: Sender<CatalogRequest>,
        client_id: String,
        signed_in: bool,
        spotify_engine: SpotifyEngine,
    ) -> Self {
        Self {
            nav: 0,
            nav_cursor: 0,
            sidebar_focus: false,
            content: Content::default(),
            history: Vec::new(),
            search: Input::default(),
            search_edit: false,
            filter_edit: false,
            search_type: 0,
            table: TableState::default(),
            modal: None,
            playback: Playback::default(),
            cover_image: None,
            cover_loading: false,
            cover_display: cover::Display::default(),
            queue: Vec::new(),
            client_id,
            signed_in,
            streaming_authorized: false,
            spotify_engine,
            pending_play: None,
            audio_error: None,
            pairing_error: None,
            track_error: None,
            local_folder: default_music_folder(),
            local_entries: Vec::new(),
            local_active: false,
            local_id: 0,
            local_volume: 100,
            local_format: String::new(),
            soloist_build: None,
            new_version: None,
            theme: Theme::default(),
            show_waveform: true,
            preference_writer: None,
            waveform_drawn: false,
            waveform: [0; local::WAVEFORM_BARS],
            loading: false,
            request_id: 0,
            message: String::new(),
            error: false,
            catalog_tx,
            player,
            list_rect: Rect::default(),
            sidebar_rect: Rect::default(),
            sidebar_rows: Vec::new(),
            sidebar_offset: 0,
            setup_button: Rect::default(),
            transport_buttons: [Rect::default(); TRANSPORT.len()],
            seek_bar: Rect::default(),
        }
    }
    fn needs_catalog_setup(&self) -> bool {
        !self.signed_in && matches!(self.nav, 0 | 1 | 2 | 4)
    }

    fn audio_problem(&self) -> Option<&str> {
        self.pairing_error
            .or(self.audio_error.as_deref())
            .or(self.track_error)
    }

    fn clear_audio_problem(&mut self) {
        self.audio_error = None;
        self.track_error = None;
    }

    fn reset_soloist_playback(&mut self) {
        self.pairing_error = None;
        self.playback = Playback::default();
        self.queue.clear();
    }
    fn update_notice(&mut self, notice: updates::Notice) {
        match notice {
            updates::Notice::Soloist(build) => {
                if build.days_left <= updates::SOLOIST_WARNING_DAYS {
                    let when = if build.days_left > 0 {
                        format!("expires in {} days", build.days_left)
                    } else {
                        "has expired".into()
                    };
                    self.notice(
                        format!(
                            "Soloist {} {when}. Update: {}",
                            build.version,
                            updates::soloist_update_command()
                        ),
                        build.days_left <= 0,
                    );
                }
                self.soloist_build = Some(build);
            }
            updates::Notice::NewVersion(tag) => {
                self.notice(
                    format!(
                        "Pulso {tag} is available. Update: {}",
                        updates::update_command()
                    ),
                    false,
                );
                self.new_version = Some(tag);
            }
        }
    }

    fn notice(&mut self, message: impl Into<String>, error: bool) {
        self.message = message.into();
        self.error = error;
    }

    fn save_preference(&self, change: preferences::Change) {
        if let Some(writer) = &self.preference_writer {
            writer.save(change);
        }
    }

    fn adjust_volume(&mut self, step: i64) {
        let local =
            self.local_active || (self.nav == LOCAL_NAV && self.playback.item.uri.is_empty());
        let current = if local {
            self.local_volume
        } else {
            self.playback.volume
        };
        self.set_volume(current.saturating_add_signed(step).min(100), local);
    }

    fn set_volume(&mut self, volume: u64, local: bool) {
        if local && self.local_volume != volume {
            self.local_volume = volume;
            self.save_preference(preferences::Change::LocalVolume(volume));
        }
        if self.local_active || !local {
            self.player.command("set_volume", json!({"volume": volume}));
        } else {
            self.notice(format!("Local volume set to {volume}%."), false);
        }
    }

    #[cfg(target_os = "linux")]
    fn media_action(&mut self, action: media::Action) {
        let ready = self.transport_ready(Transport::TogglePlay);
        let has_item = !self.playback.item.uri.is_empty();
        let can_seek = ready && has_item && self.playback.item.duration_ms > 0;
        match action {
            media::Action::Play if ready && has_item && !self.playback.playing => {
                self.transport(Transport::TogglePlay);
            }
            media::Action::Pause if ready && self.playback.playing => {
                self.transport(Transport::TogglePlay);
            }
            media::Action::Toggle if has_item => self.transport(Transport::TogglePlay),
            media::Action::Next => self.transport(Transport::Next),
            media::Action::Previous if has_item || self.playback.logged_in => {
                self.transport(Transport::Previous);
            }
            media::Action::Stop if ready && has_item => {
                if self.playback.playing {
                    self.transport(Transport::TogglePlay);
                }
                if can_seek {
                    self.seek(0);
                }
            }
            media::Action::Seek(delta) if can_seek => {
                self.seek(self.playback.position().saturating_add_signed(delta));
            }
            media::Action::Position(id, ms)
                if can_seek
                    && id == media::track_id(&self.playback.item.uri)
                    && ms <= self.playback.item.duration_ms =>
            {
                self.seek(ms);
            }
            media::Action::Volume(volume) if ready => self.set_volume(volume, self.local_active),
            _ => {}
        }
    }

    #[cfg(target_os = "linux")]
    fn media_snapshot(&self) -> media::Snapshot {
        media::Snapshot {
            item: self.playback.item.clone(),
            position_ms: self.playback.position_ms,
            received: self.playback.received,
            volume: self.playback.volume,
            playing: self.playback.playing,
            ended: self.playback.ended,
            can_play: self.transport_ready(Transport::TogglePlay),
            can_next: self.transport_ready(Transport::Next),
            can_previous: self.transport_ready(Transport::Previous),
        }
    }

    fn fetch(&mut self, url: String, append: bool) {
        if !self.signed_in {
            return;
        }
        self.request_id += 1;
        self.loading = true;
        self.content.load_error = None;
        if !append {
            self.content.items.clear();
            self.content.refresh_filter();
            self.content.selected = 0;
            self.content.next = None;
            self.content.source = Some(url.clone());
        }
        let _ = self.catalog_tx.send(CatalogRequest::Fetch {
            id: self.request_id,
            url,
            append,
        });
    }
    fn navigate(&mut self, nav: usize) {
        let Some(title) = NAV.get(nav).filter(|_| SIDEBAR.contains(&nav)) else {
            self.notice("Local file playback is available on Linux.", false);
            return;
        };
        self.nav = nav;
        self.nav_cursor = nav;
        self.sidebar_focus = false;
        self.filter_edit = false;
        self.history.clear();
        self.request_id += 1;
        self.loading = false;
        self.content = Content {
            title: (*title).into(),
            ..Content::default()
        };
        match nav {
            0 if !self.search.text.trim().is_empty() => self.search(),
            1 => self.fetch(
                "https://api.spotify.com/v1/me/tracks?limit=50".into(),
                false,
            ),
            2 => self.fetch(
                "https://api.spotify.com/v1/me/playlists?limit=50".into(),
                false,
            ),
            3 => {
                self.content.items = self.queue.clone();
                self.player.command("get_queue", json!({"limit":50}));
            }
            4 => self.fetch(
                "https://api.spotify.com/v1/me/player/recently-played?limit=50".into(),
                false,
            ),
            LOCAL_NAV => {
                self.local_entries.clear();
                self.read_folder(self.local_folder.clone(), false);
            }
            _ => {}
        }
    }
    fn read_folder(&mut self, path: PathBuf, remember: bool) {
        self.request_id += 1;
        self.loading = true;
        self.content.load_error = None;
        let _ = self.catalog_tx.send(CatalogRequest::ReadFolder {
            id: self.request_id,
            path,
            remember,
        });
    }

    fn open_local(&mut self) {
        if self.loading {
            return;
        }
        let Some(entry) = self
            .content
            .source_index(self.content.selected)
            .and_then(|index| self.local_entries.get(index))
        else {
            return;
        };
        let path = entry.path.clone();
        if entry.directory {
            self.read_folder(path, true);
            return;
        }
        self.local_active = true;
        self.local_id += 1;
        self.local_format.clear();
        self.waveform = [0; local::WAVEFORM_BARS];
        self.clear_audio_problem();
        self.pairing_error = None;
        self.pending_play = None;
        self.playback = Playback {
            buffering: true,
            volume: self.local_volume,
            ..Playback::default()
        };
        self.queue.clear();
        let _ = self.player.tx.send(player::Request::PlayLocal {
            id: self.local_id,
            #[cfg(target_os = "linux")]
            path,
            #[cfg(target_os = "linux")]
            volume: self.local_volume,
            #[cfg(target_os = "linux")]
            show_waveform: self.show_waveform,
        });
    }

    fn use_spotify(&mut self) {
        if self.local_active {
            self.local_active = false;
            self.local_format.clear();
            self.playback = Playback::default();
            let _ = self.player.tx.send(player::Request::UseSpotify);
        }
    }
    fn search(&mut self) {
        if self.search.text.trim().is_empty() {
            return;
        }
        self.nav = 0;
        self.nav_cursor = 0;
        self.content.collection = None;
        self.content.filter = None;
        self.filter_edit = false;
        self.history.clear();
        self.content.title = format!("Results for “{}”", self.search.text.trim());
        match catalog::search_url(self.search.text.trim(), TYPES[self.search_type].1) {
            Ok(url) => self.fetch(url, false),
            Err(error) => self.notice(error.to_string(), true),
        }
    }
    fn login(&mut self) {
        self.search_edit = false;
        self.notice("", false);
        self.modal = Some(Modal::Client(Input {
            text: self.client_id.clone(),
        }));
    }
    fn start_sign_in(&mut self, client_id: String) {
        self.client_id = client_id.trim().to_owned();
        self.open_sign_in(BrowserSignIn::start(&self.client_id), false);
    }

    fn open_sign_in(&mut self, attempt: Result<BrowserSignIn>, audio: bool) {
        self.notice("", false);
        self.modal = Some(match attempt {
            Ok(sign_in) => Modal::Callback {
                browser: open_browser(&sign_in.flow.url),
                sign_in: Box::new(sign_in),
                input: Input::default(),
            },
            Err(error) => {
                self.pending_play = None;
                if audio {
                    self.notice(format!("{error:#}"), true);
                    Modal::AudioSignIn
                } else {
                    Modal::SignInError(format!("{error:#}"))
                }
            }
        });
    }

    fn finish_sign_in(&mut self, callback: String) {
        if let Some(Modal::Callback { sign_in, .. }) = self.modal.take() {
            // Drop the loopback socket as soon as the callback is handed to the worker.
            let request = CatalogRequest::CompleteAuth {
                flow: sign_in.flow,
                callback,
            };
            self.modal = Some(if self.catalog_tx.send(request).is_ok() {
                Modal::Exchanging
            } else {
                Modal::SignInError("The catalog worker stopped. Reopen Pulso to sign in.".into())
            });
        }
    }

    fn poll_sign_in(&mut self) -> bool {
        let Some(Modal::Callback {
            sign_in, browser, ..
        }) = &mut self.modal
        else {
            return false;
        };
        match sign_in.poll() {
            Ok(Some(callback)) => self.finish_sign_in(callback),
            Err(error) => {
                let audio = sign_in.flow.is_audio();
                self.pending_play = None;
                self.modal = Some(if audio {
                    self.notice(format!("{error:#}"), true);
                    Modal::AudioSignIn
                } else {
                    Modal::SignInError(format!("{error:#}"))
                });
            }
            Ok(None) if matches!(browser.try_recv(), Ok(false)) => {
                self.notice("Could not open your browser. Check the default browser and press Ctrl+O to retry.", true);
            }
            Ok(None) => return false,
        }
        true
    }
    fn selected(&self) -> Option<MediaItem> {
        self.content
            .items
            .get(self.content.source_index(self.content.selected)?)
            .cloned()
    }

    fn open_actions(&mut self, current: bool) {
        let item = if current {
            Some(self.playback.item.clone())
        } else {
            self.selected()
        };
        let Some(item) = item else { return };
        let mut actions = Vec::new();
        // Playing a whole album or playlist needs only its URI, so it also works for
        // playlists whose track list Spotify does not share with apps.
        if matches!(item.kind.as_str(), "album" | "playlist") && item.share_url().is_some() {
            actions.push(ItemAction::PlayCollection);
        }
        if self.signed_in {
            if item.album_link.is_some() {
                actions.push(ItemAction::Album);
            }
            if item.artist_link.is_some() {
                actions.push(ItemAction::Artist);
            }
        }
        if item.share_url().is_some() {
            actions.push(ItemAction::CopyLink);
            if item.kind == "track" && self.playback.logged_in && !self.local_active {
                actions.push(ItemAction::Enqueue);
            }
        }
        if actions.is_empty() {
            self.notice("No Spotify actions for this item.", false);
        } else {
            self.modal = Some(Modal::Actions(Box::new(ItemMenu {
                item,
                actions,
                selected: 0,
            })));
        }
    }

    fn run_item_action(&mut self, menu: ItemMenu) {
        match menu.actions[menu.selected] {
            ItemAction::Album => {
                if let Some(link) = menu.item.album_link {
                    self.browse_item(&link.to_item("album"));
                }
            }
            ItemAction::Artist => {
                if let Some(link) = menu.item.artist_link {
                    self.browse_item(&link.to_item("artist"));
                }
            }
            ItemAction::CopyLink => {
                if let Some(url) = menu.item.share_url() {
                    let mut out = io::stdout().lock();
                    let result = write!(out, "\x1b]52;c;{}\x1b\\", STANDARD.encode(url))
                        .and_then(|()| out.flush());
                    self.notice(
                        if result.is_ok() {
                            "Spotify link sent to the terminal clipboard."
                        } else {
                            "Could not write to the terminal clipboard."
                        },
                        result.is_err(),
                    );
                }
            }
            ItemAction::Enqueue => self.enqueue(&menu.item),
            ItemAction::PlayCollection => self.play(PlaySelection {
                item: menu.item.clone(),
                collection: None,
            }),
        }
    }

    fn enqueue(&mut self, item: &MediaItem) {
        self.player.command(
            "add_to_queue",
            json!({"uri":item.uri,"title":item.title,"duration_ms":item.duration_ms}),
        );
        self.notice(format!("Adding {} to queue…", item.title), false);
    }

    fn browse_item(&mut self, item: &MediaItem) -> bool {
        let Some(url) = item.browse_url() else {
            return false;
        };
        let old = std::mem::replace(
            &mut self.content,
            Content {
                collection: matches!(item.kind.as_str(), "album" | "playlist")
                    .then(|| item.uri.clone()),
                title: item.title.clone(),
                ..Content::default()
            },
        );
        self.filter_edit = false;
        self.sidebar_focus = false;
        self.history.push((self.nav, old));
        if matches!(
            self.nav,
            QUEUE_NAV | SETTINGS_NAV | LOCAL_NAV | SERVICES_NAV
        ) {
            self.nav = 0;
            self.nav_cursor = 0;
        }
        self.fetch(url, false);
        true
    }
    fn play(&mut self, selection: PlaySelection) {
        self.use_spotify();
        self.clear_audio_problem();
        if !self.playback.logged_in {
            self.pending_play = Some(selection);
            if self.spotify_engine == SpotifyEngine::Soloist {
                if self.playback.connected {
                    self.notice(
                        "On the same Wi-Fi, choose Pulso under Connect in the Spotify mobile app.",
                        false,
                    );
                } else {
                    let _ = self.player.tx.send(player::Request::Retry);
                    self.notice("Starting Soloist. Waiting for the audio connection…", false);
                }
            } else if self.streaming_authorized {
                let _ = self.player.tx.send(player::Request::Retry);
                self.notice(
                    "Connecting audio. Your selection will play when ready.",
                    false,
                );
            } else {
                self.modal = Some(Modal::AudioSignIn);
            }
            return;
        }
        self.player.command(
            "play",
            json!({"uri":selection.item.uri, "collection":selection.collection}),
        );
        self.notice(format!("Opening {}…", selection.item.title), false);
    }

    fn transport_ready(&self, action: Transport) -> bool {
        if self.local_active {
            !self.playback.item.uri.is_empty()
                && matches!(
                    action,
                    Transport::Previous
                        | Transport::Rewind
                        | Transport::TogglePlay
                        | Transport::Forward
                )
        } else {
            self.playback.logged_in
        }
    }

    fn transport(&mut self, action: Transport) {
        if !self.transport_ready(action) {
            return;
        }
        match action {
            Transport::Shuffle => self
                .player
                .command("set_shuffle", json!({"enabled": !self.playback.shuffle})),
            Transport::Previous if self.local_active => self.seek(0),
            Transport::Previous => self.player.command("skip_prev", json!({})),
            Transport::Next => {
                self.clear_audio_problem();
                self.player.command("skip_next", json!({}));
            }
            Transport::Rewind => self.seek(self.playback.position().saturating_sub(10000)),
            Transport::Forward => self.seek(self.playback.position().saturating_add(10000)),
            Transport::TogglePlay => self.player.command(
                if self.playback.playing {
                    "pause"
                } else {
                    "play"
                },
                json!({}),
            ),
            Transport::Repeat => {
                let (first, second, enabled) = match self.playback.repeat.as_str() {
                    "off" => ("set_repeat_track", "set_repeat_context", true),
                    "context" => ("set_repeat_context", "set_repeat_track", true),
                    _ => ("set_repeat_track", "set_repeat_context", false),
                };
                self.player.command(first, json!({"enabled": false}));
                self.player.command(second, json!({"enabled": enabled}));
            }
        }
    }

    fn seek(&self, position: u64) {
        let duration = self.playback.item.duration_ms;
        let position = if duration == 0 {
            position
        } else {
            position.min(duration)
        };
        self.player
            .command("seek", json!({"position_ms": position}));
    }
    fn open(&mut self, force_play: bool) {
        if self.nav == LOCAL_NAV {
            self.open_local();
            return;
        }
        if let Some(item) = self.selected() {
            if self.nav == QUEUE_NAV && !force_play {
                if self.content.source_index(self.content.selected) == Some(0) {
                    self.transport(Transport::Next);
                } else {
                    self.notice(
                        "Select the first track in the queue or press n to play it next.",
                        false,
                    );
                }
                return;
            }
            if force_play || !self.browse_item(&item) {
                let collection = matches!(item.kind.as_str(), "track" | "episode")
                    .then(|| self.content.collection.clone())
                    .flatten();
                if force_play
                    && self.spotify_engine == SpotifyEngine::Soloist
                    && let Some(uri) = collection
                {
                    self.play(PlaySelection {
                        item: MediaItem {
                            uri,
                            title: self.content.title.clone(),
                            ..MediaItem::default()
                        },
                        collection: None,
                    });
                    return;
                }
                self.play(PlaySelection { item, collection });
            }
        }
    }
    fn back(&mut self) {
        self.filter_edit = false;
        if let Some((nav, content)) = self.history.pop() {
            self.nav = nav;
            self.nav_cursor = nav;
            self.content = content;
            if nav == QUEUE_NAV {
                self.content.items = self.queue.clone();
                self.content.refresh_filter();
            }
            self.request_id += 1;
            self.loading = false;
        }
    }
    fn move_selection(&mut self, delta: isize) {
        if self.sidebar_focus {
            let position = SIDEBAR
                .iter()
                .position(|&view| view == self.nav_cursor)
                .unwrap_or(0);
            self.nav_cursor = SIDEBAR[position.saturating_add_signed(delta).min(SIDEBAR.len() - 1)];
        } else {
            self.content.selected = self
                .content
                .selected
                .saturating_add_signed(delta)
                .min(self.content.visible_len().saturating_sub(1));
        }
    }

    fn page_down(&mut self) {
        let close_to_end = self.content.selected + 10 >= self.content.visible_len();
        if (close_to_end || self.content.filter.is_some())
            && let Some(url) = self.content.next.clone()
        {
            if !self.loading {
                self.fetch(url, true);
            }
        } else {
            self.move_selection(10);
        }
    }
    fn input(&mut self) -> Option<&mut Input> {
        match self.modal.as_mut() {
            Some(
                Modal::Client(input)
                | Modal::SoloistKey(input)
                | Modal::Reference(input)
                | Modal::Folder(input),
            ) => Some(input),
            Some(Modal::Callback { input, .. }) => Some(input),
            _ if self.search_edit => Some(&mut self.search),
            _ if self.filter_edit => self.content.filter.as_mut().map(|filter| &mut filter.input),
            _ => None,
        }
    }
    fn key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return false;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            return true;
        }
        if let Some(Modal::Actions(menu)) = &mut self.modal {
            match key.code {
                KeyCode::Esc => self.modal = None,
                KeyCode::Up | KeyCode::Char('k') => menu.selected = menu.selected.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => {
                    menu.selected = (menu.selected + 1).min(menu.actions.len() - 1)
                }
                KeyCode::Enter => {
                    if let Some(Modal::Actions(menu)) = self.modal.take() {
                        self.run_item_action(*menu);
                    }
                }
                _ => {}
            }
            return false;
        }
        if self.modal.is_some() {
            if matches!(self.modal, Some(Modal::Exchanging)) {
                return false;
            }
            if key.code == KeyCode::Esc {
                self.modal = None;
                self.pending_play = None;
                return false;
            }
            if ctrl && key.code == KeyCode::Char('o') {
                if let Some(Modal::Callback {
                    sign_in, browser, ..
                }) = &mut self.modal
                {
                    *browser = open_browser(&sign_in.flow.url);
                    self.notice("", false);
                }
                return false;
            }
            if key.code == KeyCode::Enter {
                if let Some(Modal::Callback { input, .. }) = &mut self.modal {
                    if !input.text.trim().is_empty() {
                        let callback = std::mem::take(&mut input.text);
                        self.finish_sign_in(callback);
                    }
                    return false;
                }
                match self.modal.take() {
                    Some(Modal::Client(input)) => self.start_sign_in(input.text),
                    Some(Modal::SignInError(_)) => self.login(),
                    Some(Modal::AudioSignIn) => {
                        self.open_sign_in(BrowserSignIn::start_audio(), true)
                    }
                    Some(Modal::SoloistKey(input)) => {
                        self.use_spotify();
                        self.clear_audio_problem();
                        self.reset_soloist_playback();
                        let _ = self
                            .player
                            .tx
                            .send(player::Request::StoreSoloistKey(input.text.trim().into()));
                    }
                    Some(Modal::Folder(input)) => {
                        if !input.text.is_empty() {
                            let path = input
                                .text
                                .strip_prefix("~/")
                                .and_then(|path| home_dir().map(|home| home.join(path)))
                                .unwrap_or_else(|| PathBuf::from(input.text));
                            self.read_folder(self.local_folder.join(path), true);
                        }
                    }
                    Some(Modal::Reference(input)) => {
                        match crate::providers::spotify::normalize_reference(
                            input.text.trim(),
                            false,
                        ) {
                            Ok(uri) => self.play(PlaySelection {
                                item: MediaItem {
                                    uri,
                                    title: "Spotify item".into(),
                                    ..MediaItem::default()
                                },
                                collection: None,
                            }),
                            Err(error) => self.notice(error.to_string(), true),
                        }
                    }
                    _ => {}
                }
                return false;
            }
            if let Some(input) = self.input() {
                input.key(key);
            }
            return false;
        }
        if ctrl && key.code == KeyCode::Char('l') {
            self.login();
            return false;
        }
        if self.search_edit {
            match key.code {
                KeyCode::Esc => self.search_edit = false,
                KeyCode::Enter => {
                    self.search_edit = false;
                    self.search();
                }
                _ => self.search.key(key),
            }
            return false;
        }
        if self.filter_edit {
            match key.code {
                KeyCode::Esc => {
                    self.filter_edit = false;
                    self.content.filter = None;
                    self.content.refresh_filter();
                }
                KeyCode::Enter => self.filter_edit = false,
                KeyCode::PageDown => self.page_down(),
                _ => {
                    if let Some(filter) = &mut self.content.filter {
                        filter.input.key(key);
                        self.content.selected = 0;
                        self.content.refresh_filter();
                    }
                }
            }
            return false;
        }
        match key.code {
            KeyCode::Char('q') => return true,
            KeyCode::Char('o') if ctrl && self.nav == LOCAL_NAV => {
                self.modal = Some(Modal::Folder(Input::default()))
            }
            KeyCode::Char('o') if ctrl => self.modal = Some(Modal::Reference(Input::default())),
            KeyCode::Char('/') => {
                self.nav = 0;
                self.nav_cursor = 0;
                self.sidebar_focus = false;
                if self.signed_in {
                    self.search_edit = true;
                } else {
                    self.login();
                }
            }
            KeyCode::Char('?') => self.modal = Some(Modal::Help),
            KeyCode::Char('c') if !ctrl => {
                if self.playback.item.cover_url.is_some() {
                    self.modal = Some(Modal::Cover);
                } else {
                    self.notice("No cover is available for this track.", false);
                }
            }
            KeyCode::Char('f') if !ctrl && self.nav != 5 && !self.needs_catalog_setup() => {
                self.filter_edit = true;
                self.sidebar_focus = false;
                self.content.filter.get_or_insert_with(ListFilter::default);
                self.content.refresh_filter();
            }
            KeyCode::Char('m') if !ctrl => self.open_actions(false),
            KeyCode::Char('M') if !ctrl => self.open_actions(true),
            KeyCode::Char('t') if self.nav == SETTINGS_NAV && !ctrl => {
                self.theme = self.theme.next();
                self.save_preference(preferences::Change::Theme(self.theme));
            }
            KeyCode::Char('v') if !ctrl => {
                self.show_waveform = !self.show_waveform;
                self.save_preference(preferences::Change::Waveform(self.show_waveform));
                self.waveform = [0; local::WAVEFORM_BARS];
                #[cfg(target_os = "linux")]
                if self.local_active {
                    let _ = self
                        .player
                        .tx
                        .send(player::Request::ShowLocalWaveform(self.show_waveform));
                }
                self.notice(
                    if self.show_waveform {
                        "Playback bars on."
                    } else {
                        "Playback bars off."
                    },
                    false,
                );
            }
            KeyCode::Tab | KeyCode::BackTab => self.sidebar_focus = !self.sidebar_focus,
            KeyCode::Char(c @ '1'..='9') => {
                if let Some(&view) = SIDEBAR.get(usize::from(c as u8 - b'1')) {
                    self.navigate(view);
                }
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::Home => self.content.selected = 0,
            KeyCode::End => self.content.selected = self.content.visible_len().saturating_sub(1),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::PageDown => self.page_down(),
            KeyCode::Enter if self.sidebar_focus => self.navigate(self.nav_cursor),
            KeyCode::Enter if self.needs_catalog_setup() => self.login(),
            KeyCode::Enter => self.open(ctrl),
            KeyCode::Esc if self.pending_play.is_some() => {
                self.pending_play = None;
                self.notice("Pending playback cancelled.", false);
            }
            KeyCode::Esc if self.content.filter.is_some() => {
                self.content.filter = None;
                self.content.refresh_filter();
            }
            KeyCode::Backspace if self.nav == LOCAL_NAV => {
                if let Some(parent) = self.local_folder.parent() {
                    self.read_folder(parent.into(), true);
                }
            }
            KeyCode::Backspace | KeyCode::Esc => self.back(),
            KeyCode::Char(' ') => self.transport(Transport::TogglePlay),
            KeyCode::Char('n') => self.transport(Transport::Next),
            KeyCode::Char('p') => self.transport(Transport::Previous),
            KeyCode::Left => self.transport(Transport::Rewind),
            KeyCode::Right => self.transport(Transport::Forward),
            KeyCode::Char('+') | KeyCode::Char('=') => self.adjust_volume(5),
            KeyCode::Char('-') => self.adjust_volume(-5),
            KeyCode::Char('s') if !ctrl => self.transport(Transport::Shuffle),
            KeyCode::Char('r') if !ctrl => self.transport(Transport::Repeat),
            KeyCode::Char('r') if ctrl && self.nav == LOCAL_NAV => {
                self.read_folder(self.local_folder.clone(), false)
            }
            KeyCode::Char('r') if ctrl => {
                if let Some(url) = self.content.source.clone() {
                    self.fetch(url, false);
                }
            }
            KeyCode::Char('a') if !self.local_active => {
                if let Some(item) = self.selected().filter(|i| i.kind == "track") {
                    self.enqueue(&item);
                }
            }
            KeyCode::Char('[') | KeyCode::Char(']') if self.nav == 0 && self.signed_in => {
                self.search_type = (self.search_type
                    + if key.code == KeyCode::Char(']') { 1 } else { 3 })
                    % TYPES.len();
                self.search();
            }
            KeyCode::Char('e') if self.nav == SERVICES_NAV => {
                self.clear_audio_problem();
                if self.spotify_engine == SpotifyEngine::Soloist {
                    self.use_spotify();
                    self.reset_soloist_playback();
                    let _ = self.player.tx.send(player::Request::RestartSoloist);
                    self.notice("Restarting Spotify audio…", false);
                } else if self.streaming_authorized {
                    self.use_spotify();
                    let _ = self.player.tx.send(player::Request::Retry);
                    self.notice("Connecting Spotify audio…", false);
                } else {
                    self.modal = Some(Modal::AudioSignIn);
                }
            }
            KeyCode::Char('A')
                if self.nav == SERVICES_NAV && self.spotify_engine == SpotifyEngine::Librespot =>
            {
                self.clear_audio_problem();
                self.modal = Some(Modal::AudioSignIn);
            }
            KeyCode::Char('K')
                if self.nav == SERVICES_NAV && self.spotify_engine == SpotifyEngine::Soloist =>
            {
                self.modal = Some(Modal::SoloistKey(Input::default()));
            }
            _ => {}
        }
        false
    }
    fn catalog_event(&mut self, event: CatalogEvent) {
        match event {
            CatalogEvent::Folder {
                id,
                path,
                mut entries,
                remember,
            } if id == self.request_id => {
                self.loading = false;
                if let Some(parent) = path.parent() {
                    entries.insert(
                        0,
                        local::Entry {
                            path: parent.into(),
                            directory: true,
                        },
                    );
                }
                self.content.items = entries
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| MediaItem {
                        uri: if entry.directory {
                            String::new()
                        } else {
                            url::Url::from_file_path(&entry.path)
                                .map(|url| url.into())
                                .unwrap_or_default()
                        },
                        title: if index == 0 && path.parent().is_some() {
                            "..".into()
                        } else {
                            entry.label()
                        },
                        kind: if entry.directory {
                            "directory"
                        } else {
                            "local"
                        }
                        .into(),
                        ..MediaItem::default()
                    })
                    .collect();
                self.content.selected = 0;
                if remember {
                    self.content.filter = None;
                    self.filter_edit = false;
                    self.save_preference(preferences::Change::LocalFolder(path.clone()));
                }
                self.content.refresh_filter();
                self.local_folder = path;
                self.local_entries = entries;
                self.notice(
                    "Enter opens folders or plays audio · Ctrl+O opens a path",
                    false,
                );
            }
            CatalogEvent::Page { id, page, append } if id == self.request_id => {
                self.loading = false;
                if append {
                    self.content.items.extend(page.items);
                } else {
                    self.content.items = page.items;
                }
                self.content.next = page.next;
                self.content.refresh_filter();
                self.notice(
                    format!(
                        "{} items{}",
                        self.content.items.len(),
                        if self.content.next.is_some() {
                            " · PageDown loads more"
                        } else {
                            ""
                        }
                    ),
                    false,
                );
            }
            CatalogEvent::SignedIn => {
                self.signed_in = true;
                self.modal = None;
                self.notice(
                    "Spotify connected. Search and your library are ready.",
                    false,
                );
                if self.nav != 5 {
                    self.navigate(self.nav);
                }
            }
            CatalogEvent::AudioAuthorized(token) => {
                self.use_spotify();
                self.modal = None;
                self.clear_audio_problem();
                self.notice("Connecting Spotify audio…", false);
                let _ = self.player.tx.send(player::Request::Connect(token));
            }
            CatalogEvent::AudioAuthError(message) => {
                self.pending_play = None;
                self.audio_error = Some(message.clone());
                self.notice(message, true);
                self.modal = Some(Modal::AudioSignIn);
            }
            CatalogEvent::Error { id: None, message } => {
                self.modal = Some(Modal::SignInError(message));
            }
            CatalogEvent::Error {
                id: Some(id),
                message,
            } if id == self.request_id => {
                self.loading = false;
                self.content.load_error = Some(message.clone());
                self.notice(message, true);
            }
            _ => {}
        }
    }
    fn player_event(&mut self, event: player::Event) {
        match event {
            player::Event::Local { id, update } if self.local_active && id == self.local_id => {
                match update {
                    #[cfg(target_os = "linux")]
                    local::Update::State {
                        track,
                        playing,
                        ended,
                        position_ms,
                        volume,
                    } => {
                        self.local_format = track.bit_depth.map_or_else(
                            || format!("{} · {} Hz", track.codec, track.sample_rate),
                            |bits| {
                                format!("{} · {bits}-bit · {} Hz", track.codec, track.sample_rate)
                            },
                        );
                        self.playback.item = track.item;
                        self.playback.playing = playing;
                        self.playback.ended = ended;
                        self.playback.buffering = false;
                        self.playback.position_ms = position_ms;
                        self.playback.received = Instant::now();
                        self.playback.volume = volume;
                    }
                    #[cfg(target_os = "linux")]
                    local::Update::Waveform(bars) if self.show_waveform => self.waveform = bars,
                    #[cfg(target_os = "linux")]
                    local::Update::Waveform(_) => {}
                    local::Update::Error(message) => {
                        self.playback.playing = false;
                        self.playback.buffering = false;
                        self.audio_error = Some(message);
                    }
                }
            }
            player::Event::Local { .. } => {}
            _ if self.local_active => {}
            player::Event::Message(value) => {
                self.playback.event(&value);
                if value["type"] == "playback_state" && !self.playback.item.uri.is_empty() {
                    let item = &mut self.playback.item;
                    if let Some(known) = self
                        .content
                        .items
                        .iter()
                        .chain(self.history.iter().flat_map(|(_, view)| &view.items))
                        .chain(&self.queue)
                        .find(|known| known.uri == item.uri)
                    {
                        item.cover_url = item.cover_url.take().or_else(|| known.cover_url.clone());
                        item.album_link =
                            item.album_link.take().or_else(|| known.album_link.clone());
                        item.artist_link = item
                            .artist_link
                            .take()
                            .or_else(|| known.artist_link.clone());
                    }
                }
                if value["type"] == "auth_state" && !self.playback.logged_in {
                    self.playback = Playback {
                        connected: true,
                        ..Playback::default()
                    };
                    self.queue.clear();
                    if self.nav == QUEUE_NAV {
                        self.content.items.clear();
                        self.content.refresh_filter();
                    }
                }
                if value["type"] == "playback_state" && self.playback.playing {
                    self.track_error = None;
                }
                if value["type"] == "auth_state" && self.playback.logged_in {
                    self.streaming_authorized = true;
                    self.clear_audio_problem();
                    self.pairing_error = None;
                    if let Some(item) = self.pending_play.take() {
                        self.play(item);
                    }
                }
                if value["type"] == "queue_changed" {
                    let known: std::collections::HashMap<_, _> = self
                        .queue
                        .iter()
                        .chain(self.history.iter().flat_map(|(_, view)| &view.items))
                        .chain(&self.content.items)
                        .filter(|item| item.title != item.uri)
                        .map(|item| (item.uri.as_str(), item))
                        .collect();
                    self.queue = value["upcoming"]
                        .as_array()
                        .map(|items| {
                            items
                                .iter()
                                .map(|v| {
                                    let item = MediaItem::from_engine(&v["item"]);
                                    known
                                        .get(item.uri.as_str())
                                        .map(|track| (*track).clone())
                                        .unwrap_or(item)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if self.nav == QUEUE_NAV {
                        self.content.items = self.queue.clone();
                        self.content.refresh_filter();
                    }
                }
                if value["type"] == "error" {
                    self.notice(
                        value["message"]
                            .as_str()
                            .unwrap_or("Spotify rejected the command"),
                        true,
                    );
                }
            }
            player::Event::Notice(message) => {
                if message.starts_with("Reconnecting") {
                    self.playback.connected = false;
                    self.playback.logged_in = false;
                }
                self.notice(message, false);
            }
            player::Event::Error(message) => self.audio_error = Some(message),
            player::Event::PairingFailure(message) if !self.playback.logged_in => {
                self.pairing_error = Some(message);
            }
            player::Event::PairingFailure(_) => {}
            #[cfg(librespot_engine)]
            player::Event::TrackFailure(message) => self.track_error = Some(message),
            player::Event::Disconnected => {
                self.playback = Playback::default();
                self.pending_play = None;
                self.queue.clear();
                if self.nav == QUEUE_NAV {
                    self.content.items.clear();
                    self.content.refresh_filter();
                }
            }
        }
    }
}

struct TerminalGuard;
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            DisableBracketedPaste,
            DisableMouseCapture,
            LeaveAlternateScreen,
            Show
        );
    }
}

fn default_music_folder() -> PathBuf {
    home_dir()
        .map(|home| {
            let music = home.join("Music");
            if music.is_dir() { music } else { home }
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn run(
    config: Config,
    client_id: Option<String>,
    music_dir: Option<PathBuf>,
    engine: SpotifyEngine,
) -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "The interactive player needs a terminal. Run `pulso` in your terminal, or use `pulso --help` for shell commands"
    );
    let loaded = preferences::Preferences::load(&config.data_dir);
    let preferences_error = loaded.is_err();
    let prefs = loaded.unwrap_or_default();
    let preference_writer = preferences::Writer::start(config.data_dir.clone());
    let catalog = Catalog::new(config.data_dir.clone(), client_id);
    let client_id = catalog.client_id.clone();
    let signed_in = catalog.signed_in();
    let (catalog_tx, catalog_rx) = catalog_worker(catalog);
    let streaming_authorized = Player::has_credentials(&config);
    let update_rx = updates::spawn(config.clone(), engine == SpotifyEngine::Soloist);
    let player = Player::spawn(config, engine, music_dir.is_none());
    enable_raw_mode()?;
    let _guard = TerminalGuard;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        EnableBracketedPaste,
        EnableMouseCapture,
        Hide
    )?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut app = App::new(player, catalog_tx, client_id, signed_in, engine);
    app.cover_display = cover::Display::from_terminal();
    app.streaming_authorized = streaming_authorized;
    app.theme = prefs.theme;
    app.show_waveform = prefs.show_waveform;
    app.local_volume = prefs.local_volume;
    if let Some(path) = prefs.local_folder().filter(|path| path.is_dir()) {
        app.local_folder = path;
    }
    app.preference_writer = Some(preference_writer);
    if preferences_error {
        app.notice("Could not read preferences.json. Using defaults.", true);
    }
    if let Some(path) = music_dir {
        app.local_folder = path;
        app.navigate(LOCAL_NAV);
    }
    let mut dirty = true;
    let mut last_draw = Instant::now();
    #[cfg(target_os = "linux")]
    let media = media::Controller::spawn();
    let mut artwork = None;
    loop {
        dirty |= app.poll_sign_in();
        while let Ok(event) = app.player.rx.try_recv() {
            app.player_event(event);
            dirty = true;
        }
        while let Ok(event) = catalog_rx.try_recv() {
            app.catalog_event(event);
            dirty = true;
        }
        while let Ok(notice) = update_rx.try_recv() {
            app.update_notice(notice);
            dirty = true;
        }
        #[cfg(target_os = "linux")]
        if let Some(media) = &media {
            for action in media.actions.try_iter() {
                app.media_action(action);
            }
            if dirty {
                media.publish(|| app.media_snapshot());
            }
        }
        let url = app.playback.item.cover_url.as_deref();
        if (url.is_some() || artwork.is_some())
            && artwork.get_or_insert_with(cover::Loader::spawn).update(
                url,
                &mut app.cover_image,
                &mut app.cover_loading,
            )
        {
            app.cover_display.invalidate();
            dirty = true;
        }
        if app
            .preference_writer
            .as_ref()
            .is_some_and(|writer| writer.errors.try_iter().last().is_some())
        {
            app.notice(
                "Could not save preferences.json. Check the Pulso data folder.",
                true,
            );
            dirty = true;
        }
        let refresh = if app.waveform_drawn && !app.local_active && app.modal.is_none() {
            Duration::from_millis(100)
        } else {
            Duration::from_millis(500)
        };
        if dirty || (app.playback.playing && last_draw.elapsed() >= refresh) {
            terminal.draw(|frame| draw(frame, &mut app))?;
            dirty = false;
            last_draw = Instant::now();
        }
        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(key) => {
                    if app.key(key) {
                        app.cover_display.release();
                        break;
                    }
                    dirty = true;
                }
                Event::Paste(text) => {
                    if let Some(input) = app.input() {
                        input.paste(&text);
                        if app.filter_edit {
                            app.content.selected = 0;
                            app.content.refresh_filter();
                        }
                    }
                    dirty = true;
                }
                Event::Resize(_, _) => {
                    app.cover_display.update_font();
                    dirty = true;
                }
                Event::Mouse(mouse)
                    if app.modal.is_none() && !app.search_edit && !app.filter_edit =>
                {
                    match mouse.kind {
                        MouseEventKind::ScrollDown => app.move_selection(3),
                        MouseEventKind::ScrollUp => app.move_selection(-3),
                        MouseEventKind::Down(event::MouseButton::Left) => {
                            let point = ratatui::layout::Position::new(mouse.column, mouse.row);
                            if let Some(index) = app
                                .transport_buttons
                                .iter()
                                .position(|button| button.contains(point))
                            {
                                app.transport(TRANSPORT[index]);
                            } else if app.seek_bar.contains(point) {
                                let width = u64::from(app.seek_bar.width.saturating_sub(1)).max(1);
                                let offset = u64::from(mouse.column - app.seek_bar.x);
                                app.seek(
                                    app.playback.item.duration_ms.saturating_mul(offset) / width,
                                );
                            } else if app.needs_catalog_setup() && app.setup_button.contains(point)
                            {
                                app.login();
                            } else if app.sidebar_rect.contains(point) {
                                let row = usize::from(mouse.row - app.sidebar_rect.y)
                                    + app.sidebar_offset;
                                if let Some(&Some(view)) = app.sidebar_rows.get(row) {
                                    app.navigate(view);
                                }
                            } else if app.list_rect.contains(point) {
                                let row =
                                    usize::from(mouse.row - app.list_rect.y) + app.table.offset();
                                if row < app.content.visible_len() {
                                    app.content.selected = row;
                                    app.sidebar_focus = false;
                                }
                            }
                        }
                        _ => {}
                    }
                    dirty = true;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::{Color, Modifier};

    fn test_app() -> App {
        let (tx, _) = mpsc::channel();
        App::new(
            Player::fake(),
            tx,
            String::new(),
            false,
            SpotifyEngine::Librespot,
        )
    }

    fn screen_text(app: &mut App, width: u16, height: u16) -> String {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .chunks(usize::from(width))
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn setup_shortcuts_stay_visible_on_compact_catalog_screens() {
        let mut app = test_app();
        for nav in [0, 1, 2, 4] {
            app.navigate(nav);
            app.player_event(player::Event::Notice("Spotify audio connected".into()));
            for (width, height) in [(72, 22), (80, 24)] {
                let screen = screen_text(&mut app, width, height);
                assert!(screen.contains("Set up Spotify"), "{screen}");
                assert!(screen.contains("Enter / Ctrl+L"), "{screen}");
            }
        }
        for nav in [3, 5] {
            app.navigate(nav);
            assert!(!screen_text(&mut app, 80, 24).contains("Set up Spotify"));
            app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            assert!(app.modal.is_none());
        }
    }

    #[test]
    fn gruvbox_is_default_and_settings_switch_the_palette() {
        let mut app = test_app();
        app.navigate(SETTINGS_NAV);
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(72, 22)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        assert_eq!(
            terminal.backend().buffer().cell((0, 0)).unwrap().bg,
            Color::Rgb(40, 40, 40)
        );
        assert!(
            screen_text(&mut app, 72, 22)
                .contains(&format!("Theme             {}", Theme::Gruvbox.name()))
        );

        app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        assert_eq!(
            terminal.backend().buffer().cell((0, 0)).unwrap().bg,
            Color::Rgb(12, 15, 23)
        );
        assert!(
            screen_text(&mut app, 72, 22)
                .contains(&format!("Theme             {}", Theme::Classic.name()))
        );

        app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert_eq!(app.theme, Theme::Gruvbox);
    }

    #[test]
    fn setup_keys_open_the_saved_client_and_escape_returns_to_the_catalog() {
        let (tx, _) = mpsc::channel();
        let mut app = App::new(
            Player::fake(),
            tx,
            "saved-client".into(),
            false,
            SpotifyEngine::Librespot,
        );
        for (code, modifiers) in [
            (KeyCode::Enter, KeyModifiers::NONE),
            (KeyCode::Char('l'), KeyModifiers::CONTROL),
            (KeyCode::Char('/'), KeyModifiers::NONE),
        ] {
            app.key(KeyEvent::new(code, modifiers));
            assert!(
                matches!(&app.modal, Some(Modal::Client(input)) if input.text == "saved-client")
            );
            app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            assert!(app.modal.is_none());
        }
    }

    #[test]
    fn sign_in_unlocks_and_loads_the_selected_library_view() {
        let mut app = test_app();
        let (tx, requests) = mpsc::channel();
        app.catalog_tx = tx;
        app.search.text = "song".into();
        for nav in [0, 1, 4, 2] {
            app.navigate(nav);
        }
        assert!(matches!(
            requests.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        app.catalog_event(CatalogEvent::SignedIn);
        assert!(matches!(
            requests.try_recv(),
            Ok(CatalogRequest::Fetch { url, append: false, .. })
                if url.contains("/me/playlists")
        ));
        assert!(!screen_text(&mut app, 72, 22).contains("Set up Spotify"));
        app.key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
        assert!(app.search_edit);
    }

    #[test]
    fn first_track_waits_for_audio_authorization_and_escape_cancels() {
        let mut app = test_app();
        app.signed_in = true;
        app.content.items.push(MediaItem {
            uri: "spotify:track:0123456789abcdefghijAB".into(),
            title: "Test track".into(),
            ..MediaItem::default()
        });
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        app.key(enter);
        assert!(matches!(app.modal, Some(Modal::AudioSignIn)));
        assert_eq!(app.pending_play.as_ref().unwrap().item.title, "Test track");
        assert!(screen_text(&mut app, 72, 22).contains("CONNECT SPOTIFY AUDIO"));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.pending_play.is_none());
        app.key(enter);
        app.modal = None;
        app.player_event(player::Event::Message(json!({
            "type": "auth_state", "logged_in": true
        })));
        assert!(app.streaming_authorized);
        assert!(app.pending_play.is_none());
        assert!(app.message.contains("Opening Test track"));
    }

    #[test]
    fn opening_a_track_keeps_its_collection_through_audio_authorization() {
        let mut app = test_app();
        let album = "spotify:album:0123456789abcdefghijAB";
        app.content.items.push(MediaItem {
            uri: album.into(),
            kind: "album".into(),
            ..MediaItem::default()
        });
        app.open(false);
        assert_eq!(app.content.collection.as_deref(), Some(album));
        app.content.items.push(MediaItem {
            uri: "spotify:track:0123456789abcdefghijCD".into(),
            kind: "track".into(),
            ..MediaItem::default()
        });
        app.open(false);
        assert_eq!(
            app.pending_play.as_ref().unwrap().collection.as_deref(),
            Some(album)
        );
        app.back();
        assert!(app.content.collection.is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn local_file_selection_works_without_a_spotify_account() {
        let mut app = test_app();
        app.navigate(LOCAL_NAV);
        let folder = PathBuf::from("/music");
        app.catalog_event(CatalogEvent::Folder {
            id: app.request_id,
            path: folder.clone(),
            entries: vec![local::Entry {
                path: folder.join("example.flac"),
                directory: false,
            }],
            remember: false,
        });
        assert!(screen_text(&mut app, 80, 24).contains("Local files"));
        app.content.selected = 1;
        app.open(false);
        assert!(app.local_active && app.playback.buffering);
        assert!(app.modal.is_none());
    }

    #[test]
    fn playlist_failure_is_visible_and_retry_keeps_the_playlist_open() {
        let (tx, rx) = mpsc::channel();
        let mut app = App::new(
            Player::fake(),
            tx,
            String::new(),
            true,
            SpotifyEngine::Soloist,
        );
        app.nav = 2;
        app.content.items.push(MediaItem {
            kind: "playlist".into(),
            uri: "spotify:playlist:0123456789abcdefghijAB".into(),
            title: "My playlist".into(),
            ..MediaItem::default()
        });
        app.open(false);
        let CatalogRequest::Fetch {
            id,
            url,
            append: false,
        } = rx.try_recv().unwrap()
        else {
            panic!("expected playlist request");
        };
        assert!(url.contains("/playlists/0123456789abcdefghijAB/items?"));
        app.catalog_event(CatalogEvent::Error {
            id: Some(id),
            message: "Spotify refused this playlist (HTTP 403). If you own it, reconnect with Ctrl+L using the owner's Spotify account.".into(),
        });
        let screen = screen_text(&mut app, 72, 22);
        assert!(screen.contains("Could not load this view") && screen.contains("HTTP 403"));
        assert!(!screen.contains("Nothing here yet"));

        app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        assert!(
            matches!(rx.try_recv(), Ok(CatalogRequest::Fetch { url: retry, append: false, .. }) if retry == url)
        );
        assert!(app.content.load_error.is_none());
        assert_eq!(app.content.title, "My playlist");
    }

    #[test]
    fn filtering_selects_original_items_and_applies_to_loaded_pages() {
        let mut app = test_app();
        app.signed_in = true;
        app.nav = 2;
        let track = |title: &str, artist: &str, album: &str| MediaItem {
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            ..MediaItem::default()
        };
        app.content.items = vec![
            track("Other song", "Other artist", "Other album"),
            track("One More Time", "Daft Punk", "Discovery"),
        ];
        let mut key = |code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        key(KeyCode::Char('f'));
        for ch in "PUNK discovery".chars() {
            key(KeyCode::Char(ch));
        }
        key(KeyCode::Enter);
        assert_eq!(app.content.visible_len(), 1);
        assert_eq!(app.content.source_index(0), Some(1));
        assert_eq!(app.selected().unwrap().title, "One More Time");
        app.catalog_event(CatalogEvent::Page {
            id: app.request_id,
            page: Page {
                items: vec![
                    track("Digital Love", "Daft Punk", "Discovery"),
                    track("Da Funk", "Daft Punk", "Homework"),
                ],
                next: None,
            },
            append: true,
        });
        assert_eq!(app.content.visible_len(), 2);
        let screen = screen_text(&mut app, 95, 25);
        assert!(screen.contains("2/4") && screen.contains("Digital Love"));
        assert!(!screen.contains("Da Funk"));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.content.visible_len(), 4);
    }

    #[test]
    fn item_actions_open_the_linked_album_and_return_to_the_list() {
        let (tx, rx) = mpsc::channel();
        let mut app = App::new(
            Player::fake(),
            tx,
            String::new(),
            true,
            SpotifyEngine::Soloist,
        );
        app.nav = 2;
        app.content.items = vec![MediaItem::from_api(&json!({
            "type": "track", "name": "Digital Love", "uri": "spotify:track:0123456789abcdefghijAB",
            "album": {"name": "Discovery", "uri": "spotify:album:0123456789abcdefghijCD"},
            "artists": [{"name": "Daft Punk", "uri": "spotify:artist:0123456789abcdefghijEF"}]
        })).unwrap()];
        assert_eq!(
            app.content.items[0].share_url().as_deref(),
            Some("https://open.spotify.com/track/0123456789abcdefghijAB")
        );
        app.key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
        let screen = screen_text(&mut app, 72, 22);
        for label in ["Open album", "Browse artist albums", "Copy Spotify link"] {
            assert!(screen.contains(label));
        }
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(
            matches!(rx.try_recv(), Ok(CatalogRequest::Fetch { url, .. }) if url.contains("/albums/0123456789abcdefghijCD/tracks"))
        );
        assert_eq!(app.content.title, "Discovery");
        app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(app.selected().unwrap().title, "Digital Love");
    }

    #[test]
    fn cover_opens_on_a_compact_terminal_without_hiding_track_details() {
        let mut app = test_app();
        app.signed_in = true;
        app.playback.item.title = "Discovery".into();
        app.playback.item.uri = "spotify:track:0123456789abcdefghijAB".into();
        app.playback.item.cover_url = Some("https://i.scdn.co/image/example".into());
        app.cover_image = Some(image::RgbImage::from_fn(32, 32, |x, y| {
            if (x + y) % 4 < 2 {
                image::Rgb([17, 29, 47])
            } else {
                image::Rgb([217, 229, 247])
            }
        }));
        app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        let screen = screen_text(&mut app, 72, 22);
        assert!(screen.contains(" COVER ") && screen.contains("Discovery"));
        assert!(
            screen.contains([
                '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟'
            ]) && screen.contains("Esc Close")
        );
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.modal.is_none());
    }

    #[test]
    fn catalog_notices_do_not_hide_audio_errors() {
        let mut app = test_app();
        app.signed_in = true;
        app.player_event(player::Event::Error("Check your audio output.".into()));
        app.notice("Catalog refreshed", false);
        let screen = screen_text(&mut app, 72, 22);
        assert!(screen.contains("Audio needs attention"));
        assert!(screen.contains("Check your audio output."));
    }

    #[test]
    fn queue_displays_engine_order_and_keeps_known_titles_after_navigation() {
        let mut app = test_app();
        let first = "spotify:track:0123456789abcdefghijAB";
        let second = "spotify:track:0123456789abcdefghijCD";
        app.content.items.push(MediaItem {
            uri: second.into(),
            title: "Known collection track".into(),
            ..MediaItem::default()
        });
        let entry = |uri| {
            json!({"item": {
                "uri": uri, "entity_type": "track", "decorations": {"identity": {"name": uri}}
            }})
        };
        app.player_event(player::Event::Message(json!({
            "type": "queue_changed",
            "upcoming": [entry(first), entry(second)],
        })));
        app.navigate(3);
        assert_eq!(app.content.items[0].uri, first);
        assert_eq!(app.content.items[1].title, "Known collection track");
        app.player_event(player::Event::Message(json!({
            "type": "queue_changed",
            "upcoming": [entry(second)],
        })));
        assert_eq!(app.content.items.len(), 1);
        assert_eq!(app.content.items[0].title, "Known collection track");
    }

    #[test]
    fn typing_q_in_search_does_not_quit_and_unicode_backspace_is_safe() {
        let mut app = test_app();
        app.search_edit = true;
        assert!(!app.key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)));
        app.search.text.push('ñ');
        app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(app.search.text, "q");
    }

    #[test]
    fn stale_search_responses_cannot_replace_the_current_view() {
        let mut app = test_app();
        app.request_id = 2;
        app.catalog_event(CatalogEvent::Page {
            id: 1,
            page: Page {
                items: vec![MediaItem::default()],
                next: None,
            },
            append: false,
        });
        assert!(app.content.items.is_empty());
    }

    #[test]
    fn renderer_handles_small_and_full_terminal_sizes() {
        use ratatui::backend::TestBackend;
        let mut app = test_app();
        for (width, height) in [(50, 15), (80, 24), (120, 40), (160, 50)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        }
        app.modal = Some(Modal::Help);
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
    }

    #[test]
    fn services_view_holds_account_and_audio_state() {
        let mut app = test_app();
        app.signed_in = true;
        app.spotify_engine = SpotifyEngine::Soloist;
        let key = char::from(b'0' + nav_key(SERVICES_NAV) as u8);
        app.key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
        assert_eq!(app.nav, SERVICES_NAV);
        for (width, height) in [(72, 22), (120, 36)] {
            let screen = screen_text(&mut app, width, height);
            assert!(screen.contains("SERVICES"), "{screen}");
            assert!(screen.contains("● Connected"), "{screen}");
            assert!(!screen.contains("Catalog connected"), "{screen}");
            assert!(!screen.contains("SOLOIST"), "{screen}");
            assert!(screen.contains("Audio · Soloist"), "{screen}");
        }
        app.key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT));
        assert!(matches!(app.modal, Some(Modal::SoloistKey(_))));
    }

    #[test]
    fn services_show_update_and_soloist_expiry_notices() {
        let mut app = test_app();
        app.spotify_engine = SpotifyEngine::Soloist;
        app.navigate(SERVICES_NAV);
        app.update_notice(updates::Notice::Soloist(SoloistBuild {
            version: "1.4.0.29".into(),
            days_left: 85,
        }));
        let screen = screen_text(&mut app, 120, 36);
        assert!(screen.contains("1.4.0.29 · expires in 85 days"), "{screen}");
        assert!(!screen.contains("--update-soloist"), "{screen}");
        assert!(
            screen.contains(concat!("v", env!("CARGO_PKG_VERSION"))),
            "{screen}"
        );

        app.update_notice(updates::Notice::Soloist(SoloistBuild {
            version: "1.4.0.29".into(),
            days_left: 3,
        }));
        app.update_notice(updates::Notice::NewVersion("v99.0.0".into()));
        let screen = screen_text(&mut app, 120, 36);
        assert!(screen.contains("expires in 3 days"), "{screen}");
        assert!(
            screen.contains(updates::soloist_update_command()),
            "{screen}"
        );
        assert!(screen.contains("v99.0.0 available"), "{screen}");
        assert!(app.message.contains("v99.0.0"));

        app.update_notice(updates::Notice::Soloist(SoloistBuild {
            version: "1.4.0.29".into(),
            days_left: -1,
        }));
        assert!(app.error && app.message.contains("has expired"));
    }

    #[test]
    fn albums_and_playlists_can_be_played_from_the_actions_menu() {
        let mut app = test_app();
        app.signed_in = true;
        app.nav = 2;
        app.content.items = vec![MediaItem {
            uri: "spotify:playlist:4uLU6hMCjMI75M1A2tKUQC".into(),
            title: "Not mine".into(),
            kind: "playlist".into(),
            ..MediaItem::default()
        }];
        app.open_actions(false);
        let Some(Modal::Actions(menu)) = &app.modal else {
            panic!("actions menu");
        };
        assert_eq!(menu.actions.first(), Some(&ItemAction::PlayCollection));
        assert_eq!(ItemAction::PlayCollection.label(), "Play from the start");
    }

    #[test]
    fn sidebar_pins_services_and_settings_below_the_library() {
        for height in [SIDEBAR.len(), 14, 30] {
            let (rows, rule) = view::sidebar_rows_for_test(height);
            let views: Vec<_> = rows.iter().flatten().copied().collect();
            assert_eq!(views, SIDEBAR);
            if height > SIDEBAR.len() {
                assert_eq!(rows[rule], None);
                assert_eq!(rows.get(rule + 1), Some(&Some(SERVICES_NAV)));
            }
            if height >= 14 {
                assert_eq!(rows.len(), height, "fills the panel");
            }
        }
        let mut app = test_app();
        app.sidebar_focus = true;
        app.nav_cursor = SIDEBAR[SIDEBAR.len() - 2];
        app.move_selection(1);
        assert_eq!(app.nav_cursor, SETTINGS_NAV);
        app.move_selection(1);
        assert_eq!(app.nav_cursor, SETTINGS_NAV);
    }

    #[test]
    fn help_shows_the_package_version_below_shortcuts() {
        let mut app = test_app();
        app.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        for (width, height) in [(72, 22), (100, 30)] {
            let screen = screen_text(&mut app, width, height);
            let close = screen.find("Close / cancel").expect("visible shortcuts");
            let version = screen
                .find(concat!("Pulso v", env!("CARGO_PKG_VERSION")))
                .expect("visible version footer");
            assert!(version > close);
        }
    }

    #[test]
    fn soloist_retains_the_selected_track_until_pairing_completes() {
        let mut app = test_app();
        app.spotify_engine = SpotifyEngine::Soloist;
        app.signed_in = true;
        app.player_event(player::Event::Message(
            json!({"type": "auth_state", "logged_in": false}),
        ));
        app.content.collection = Some("spotify:album:example".into());
        app.content.title = "Test album".into();
        app.content.items.push(MediaItem {
            kind: "track".into(),
            uri: "spotify:track:example".into(),
            title: "Test track".into(),
            ..MediaItem::default()
        });
        app.open(true);
        assert_eq!(
            app.pending_play.as_ref().unwrap().item.uri,
            "spotify:album:example"
        );
        app.open(false);
        assert!(app.modal.is_none());
        assert_eq!(
            app.pending_play.as_ref().unwrap().item.uri,
            "spotify:track:example"
        );
        let screen = screen_text(&mut app, 72, 22);
        assert!(screen.contains("Pair Pulso with Spotify"));
        assert!(screen.contains("Spotify mobile app"));
        app.player_event(player::Event::PairingFailure("Spotify refused pairing"));
        app.open(false);
        assert!(screen_text(&mut app, 72, 22).contains("Spotify refused pairing"));
        app.player_event(player::Event::Message(
            json!({"type": "auth_state", "logged_in": true}),
        ));
        assert!(app.audio_problem().is_none());
        assert!(app.pending_play.is_none());
        assert!(app.message.contains("Opening Test track"));
    }

    #[test]
    fn compact_player_renders_seven_distinct_click_targets() {
        let mut app = test_app();
        app.signed_in = true;
        app.playback.logged_in = true;
        app.playback.shuffle = true;
        app.playback.repeat = "track".into();
        let ready = screen_text(&mut app, 72, 22);
        for label in ["Mix", "Prev", "−10s", "Play", "+10s", "Next", "Loop 1"] {
            assert!(ready.contains(label));
        }
        assert!(
            app.transport_buttons
                .iter()
                .all(|rect| rect.width > 0 && rect.height == 1)
        );
        assert!(
            app.transport_buttons
                .windows(2)
                .all(|pair| pair[0].right() <= pair[1].x)
        );
        app.playback.logged_in = false;
        screen_text(&mut app, 72, 22);
        assert!(app.transport_buttons.iter().all(|rect| rect.is_empty()));
    }

    #[test]
    fn playback_bars_move_stop_and_can_be_hidden_in_the_compact_player() {
        let mut app = test_app();
        app.signed_in = true;
        app.playback.logged_in = true;
        app.playback.playing = true;
        app.playback.item = MediaItem {
            uri: "spotify:track:example".into(),
            title: "Test track".into(),
            duration_ms: 60_000,
            ..MediaItem::default()
        };
        let first = screen_text(&mut app, 72, 22);
        assert!(first.contains("PLAYBACK MOTION"));
        assert!(app.waveform_drawn);
        assert!(app.seek_bar.width >= 48);
        let meter = |text: &str| {
            text.lines()
                .filter(|line| line.contains(['▁', '▃', '▅', '▇', '█']))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let first_meter = meter(&first);
        assert!(!first_meter.is_empty());
        app.playback.position_ms = 830;
        assert_ne!(meter(&screen_text(&mut app, 72, 22)), first_meter);
        app.playback.playing = false;
        let paused = screen_text(&mut app, 72, 22);
        assert!(paused.contains("PAUSED") && paused.contains("········"));
        app.key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        assert!(!screen_text(&mut app, 72, 22).contains("PLAYBACK MOTION"));
        assert!(!app.waveform_drawn);
    }

    #[test]
    fn playback_progress_is_bounded_by_track_duration() {
        let mut playback = Playback::default();
        playback.item.duration_ms = 1000;
        playback.position_ms = 5000;
        assert_eq!(playback.position(), 1000);
    }

    #[test]
    fn library_and_playback_render_real_model_data() {
        use ratatui::backend::TestBackend;
        let mut app = test_app();
        app.signed_in = true;
        app.spotify_engine = SpotifyEngine::Soloist;
        app.nav = 1;
        app.nav_cursor = 1;
        app.content.title = "Liked songs".into();
        for (i, (title, artist, album)) in [
            ("Night Signals", "The Quiet Hours", "Afterglow"),
            ("Soft Focus", "Northbound", "In Motion"),
            ("A Place to Begin", "June Atlas", "Open Windows"),
            ("The Long Way Home", "The Quiet Hours", "Afterglow"),
            ("Paper Satellites", "Vela", "Orbit"),
            ("Slow Morning", "June Atlas", "Open Windows"),
            ("Blue Hour", "Northbound", "In Motion"),
        ]
        .into_iter()
        .enumerate()
        {
            app.content.items.push(MediaItem {
                uri: format!("fixture:{i}"),
                title: title.into(),
                artist: artist.into(),
                album: album.into(),
                kind: "track".into(),
                duration_ms: 230000 + i as u64 * 10000,
                ..MediaItem::default()
            });
        }
        app.playback.item = app.content.items[0].clone();
        app.playback.connected = true;
        app.playback.logged_in = true;
        app.playback.playing = true;
        app.playback.position_ms = 83000;
        app.playback.volume = 45;
        app.message = "Visual test fixture · sample tracks · no live account data".into();
        let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let text = buffer
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(text.contains("Night Signals"));
        assert!(text.contains("NOW PLAYING"));
        assert!(!text.contains("DISCOVER"));
        if let Some(path) = std::env::var_os("PULSO_SNAPSHOT_PATH") {
            let color = |color| match color {
                Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
                _ => "#e2e8f2".into(),
            };
            let cells = buffer.content().iter().map(|cell| json!({"s":cell.symbol(),"fg":color(cell.fg),"bg":color(cell.bg),"bold":cell.modifier.contains(Modifier::BOLD)})).collect::<Vec<_>>();
            std::fs::write(
                path,
                serde_json::to_vec(&json!({"width":120,"height":36,"cells":cells})).unwrap(),
            )
            .unwrap();
        }
    }
}
