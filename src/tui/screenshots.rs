//! Reproducible documentation screenshots.
//!
//! Renders the real terminal UI with sample data (no account, no network) and
//! writes SVG images to `docs/images`. Regenerate them after UI changes with:
//!
//! ```sh
//! cargo test screenshots -- --ignored
//! ```

use std::{fmt::Write as _, fs, path::Path, sync::mpsc};

use ratatui::{Terminal, backend::TestBackend, buffer::Buffer, style::Color};

use super::*;

const WIDTH: u16 = 120;
const HEIGHT: u16 = 34;
const CELL_W: f32 = 8.4;
const CELL_H: f32 = 18.0;
const PAD: f32 = 16.0;
const TITLE_BAR: f32 = 28.0;

const TRACKS: [(&str, &str, &str); 9] = [
    ("Night Signals", "The Quiet Hours", "Afterglow"),
    ("Soft Focus", "Northbound", "In Motion"),
    ("A Place to Begin", "June Atlas", "Open Windows"),
    ("The Long Way Home", "The Quiet Hours", "Afterglow"),
    ("Paper Satellites", "Vela", "Orbit"),
    ("Slow Morning", "June Atlas", "Open Windows"),
    ("Blue Hour", "Northbound", "In Motion"),
    ("Coastline", "Vela", "Orbit"),
    ("Last Light", "The Quiet Hours", "Afterglow"),
];

fn demo_app() -> App {
    let (tx, _) = mpsc::channel();
    let mut app = App::new(
        Player::fake(),
        tx,
        String::new(),
        true,
        SpotifyEngine::Soloist,
    );
    app.local_folder = PathBuf::from("/home/you/Music");
    app.queue = Vec::new();
    app.playback.connected = true;
    app.playback.logged_in = true;
    app.playback.playing = true;
    app.playback.volume = 60;
    app.playback.repeat = "off".into();
    app.soloist_build = Some(updates::SoloistBuild {
        version: "1.4.0.32".into(),
        days_left: 84,
    });
    app
}

fn tracks() -> Vec<MediaItem> {
    TRACKS
        .iter()
        .enumerate()
        .map(|(index, (title, artist, album))| MediaItem {
            uri: format!("sample:track:{index}"),
            title: (*title).into(),
            artist: (*artist).into(),
            album: (*album).into(),
            kind: "track".into(),
            duration_ms: 198_000 + index as u64 * 13_000,
            ..MediaItem::default()
        })
        .collect()
}

fn play(app: &mut App, item: &MediaItem, position_ms: u64) {
    app.playback.item = item.clone();
    app.playback.position_ms = position_ms;
    app.playback.received = Instant::now();
}

fn render(app: &mut App) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| view::draw(frame, app)).unwrap();
    terminal.backend().buffer().clone()
}

fn hex(color: Color, fallback: &str) -> String {
    match color {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Black => "#000000".into(),
        Color::White => "#ffffff".into(),
        Color::Gray => "#c0c0c0".into(),
        Color::DarkGray => "#808080".into(),
        _ => fallback.into(),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Converts a rendered buffer to an SVG that looks like a terminal window.
fn to_svg(buffer: &Buffer, title: &str) -> String {
    let background = hex(buffer[(0, 0)].bg, "#282828");
    let width = PAD * 2.0 + f32::from(WIDTH) * CELL_W;
    let height = TITLE_BAR + PAD * 2.0 + f32::from(HEIGHT) * CELL_H;
    let mut svg = String::new();
    let _ = write!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" role="img" aria-label="{title}">
<title>{title}</title>
<style>text{{font-family:'JetBrains Mono','Cascadia Mono','SF Mono',Menlo,Consolas,'DejaVu Sans Mono',monospace;font-size:14px;white-space:pre}}</style>
<rect width="{width}" height="{height}" rx="10" fill="{background}"/>
<circle cx="20" cy="15" r="5.5" fill="#ff5f57"/><circle cx="38" cy="15" r="5.5" fill="#febc2e"/><circle cx="56" cy="15" r="5.5" fill="#28c840"/>
"##
    );
    for y in 0..HEIGHT {
        let top = TITLE_BAR + PAD + f32::from(y) * CELL_H;
        let mut x = 0;
        while x < WIDTH {
            let cell = &buffer[(x, y)];
            let style = (cell.fg, cell.bg, cell.modifier);
            let start = x;
            // Each run of non-space cells becomes its own <text>, so spacing never
            // depends on how a renderer handles whitespace.
            let mut segments: Vec<(u16, String)> = Vec::new();
            let mut current: Option<(u16, String)> = None;
            while x < WIDTH {
                let next = &buffer[(x, y)];
                if (next.fg, next.bg, next.modifier) != style {
                    break;
                }
                let symbol = next.symbol();
                if symbol.trim().is_empty() {
                    segments.extend(current.take());
                } else {
                    current
                        .get_or_insert_with(|| (x, String::new()))
                        .1
                        .push_str(symbol);
                }
                x += 1;
            }
            segments.extend(current.take());
            let left = PAD + f32::from(start) * CELL_W;
            let run = f32::from(x - start) * CELL_W;
            let bg = hex(style.1, &background);
            if bg != background {
                let _ = writeln!(
                    svg,
                    r#"<rect x="{left}" y="{top}" width="{run}" height="{CELL_H}" fill="{bg}" shape-rendering="crispEdges"/>"#
                );
            }
            let weight = if style.2.contains(ratatui::style::Modifier::BOLD) {
                r#" font-weight="bold""#
            } else {
                ""
            };
            for (column, text) in &segments {
                let length = text.chars().count() as f32 * CELL_W;
                let _ = writeln!(
                    svg,
                    r#"<text x="{}" y="{}" fill="{}" textLength="{length}" lengthAdjust="spacingAndGlyphs"{weight}>{}</text>"#,
                    PAD + f32::from(*column) * CELL_W,
                    top + CELL_H * 0.75,
                    hex(style.0, "#ebdbb2"),
                    escape(text)
                );
            }
        }
    }
    svg.push_str("</svg>\n");
    svg
}

fn save(name: &str, title: &str, app: &mut App) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/images");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(name), to_svg(&render(app), title)).unwrap();
}

#[test]
#[ignore = "writes docs/images; run with --ignored after UI changes"]
fn screenshots() {
    let items = tracks();

    let mut app = demo_app();
    app.nav = 1;
    app.nav_cursor = 1;
    app.content.title = "Liked songs".into();
    app.content.items = items.clone();
    app.content.selected = 3;
    play(&mut app, &items[0], 83_000);
    app.message = "Sample data · no account".into();
    save("player.svg", "Pulso playing from Liked songs", &mut app);

    let mut app = demo_app();
    app.nav = 0;
    app.search.text = "quiet hours".into();
    app.search_type = 1;
    app.content.title = "Albums · quiet hours".into();
    app.content.items = ["Afterglow", "Quiet Hours (Live)", "Night Signals EP"]
        .iter()
        .enumerate()
        .map(|(index, title)| MediaItem {
            uri: format!("sample:album:{index}"),
            title: (*title).into(),
            artist: "The Quiet Hours".into(),
            kind: "album".into(),
            ..MediaItem::default()
        })
        .collect();
    play(&mut app, &items[4], 41_000);
    app.message = "3 albums".into();
    save("search.svg", "Searching albums in Pulso", &mut app);

    let mut app = demo_app();
    app.navigate(SERVICES_NAV);
    play(&mut app, &items[2], 120_000);
    app.message.clear();
    save("services.svg", "Pulso Services view", &mut app);

    let mut app = demo_app();
    app.navigate(SETTINGS_NAV);
    play(&mut app, &items[2], 120_000);
    app.message.clear();
    save("settings.svg", "Pulso Settings view", &mut app);

    let mut app = demo_app();
    app.nav = 1;
    app.content.title = "Liked songs".into();
    app.content.items = items.clone();
    play(&mut app, &items[0], 83_000);
    app.modal = Some(Modal::Help);
    save("help.svg", "Pulso keyboard shortcuts", &mut app);
}
