use std::{
    io::{self, Cursor, Read, Write},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

use anyhow::{Result, ensure};
use image::{DynamicImage, ImageReader, Limits, RgbImage, imageops::FilterType};
use ratatui::{
    Frame,
    layout::{Rect, Size},
    style::Color,
};
use ratatui_image::{
    FontSize, Resize, StatefulImage,
    protocol::{StatefulProtocol, StatefulProtocolType, kitty::StatefulKitty},
};
use url::Url;

const MAX_BYTES: u64 = 1_048_576;
const MAX_DIMENSION: u32 = 1536;
const COVER_EDGE: u32 = 640;

#[derive(Clone, Copy)]
enum Graphics {
    Kitty(u32),
    Sixel,
    Iterm2,
}

fn graphics(term: &str, program: &str, tmux: bool) -> Option<Graphics> {
    if tmux || program == "tmux" || term.starts_with("tmux") || term.starts_with("screen") {
        return None;
    }
    match (term, program) {
        ("xterm-kitty" | "xterm-ghostty", _) | (_, "kitty" | "ghostty") => {
            Some(Graphics::Kitty(rand::random::<u32>().max(1)))
        }
        ("foot" | "foot-extra" | "xterm-sixel" | "mlterm", _) => Some(Graphics::Sixel),
        ("wezterm", _) | (_, "WezTerm" | "iTerm.app") => Some(Graphics::Iterm2),
        _ => None,
    }
}

pub(super) struct Display {
    graphics: Option<Graphics>,
    font: FontSize,
    native: Option<Box<StatefulProtocol>>,
    blocks: Option<Blocks>,
    truecolor: bool,
}

struct Blocks {
    size: Size,
    cells: Vec<(&'static str, Color, Color)>,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            graphics: None,
            font: FontSize::new(10, 20),
            native: None,
            blocks: None,
            truecolor: false,
        }
    }
}

impl Display {
    pub fn from_terminal() -> Self {
        let term = std::env::var("TERM").unwrap_or_default();
        let program = std::env::var("TERM_PROGRAM").unwrap_or_default();
        let graphics = graphics(&term, &program, std::env::var_os("TMUX").is_some());
        let mut display = Self {
            graphics,
            truecolor: graphics.is_some()
                || term.ends_with("-direct")
                || std::env::var("COLORTERM")
                    .is_ok_and(|value| matches!(value.as_str(), "truecolor" | "24bit")),
            ..Self::default()
        };
        display.update_font();
        display
    }

    pub fn update_font(&mut self) {
        if let Ok(size) = crossterm::terminal::window_size()
            && size.columns > 0
            && size.rows > 0
        {
            let width = size.width / size.columns;
            let height = size.height / size.rows;
            if (1..=128).contains(&width)
                && (1..=128).contains(&height)
                && (self.font.width != width || self.font.height != height)
            {
                self.font = FontSize::new(width, height);
                self.invalidate();
            }
        }
    }

    pub fn invalidate(&mut self) {
        self.native = None;
        self.blocks = None;
    }

    pub fn release(&self) {
        if let Some(Graphics::Kitty(id)) = self.graphics {
            let mut output = io::stdout().lock();
            let _ = write!(output, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\");
            let _ = output.flush();
        }
    }

    pub fn inline_width(&self, height: u16) -> u16 {
        (height * self.font.height)
            .div_ceil(self.font.width)
            .clamp(4, 20)
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, image: &RgbImage) {
        if area.is_empty() || image.is_empty() {
            return;
        }
        if let Some(graphics) = self.graphics {
            let protocol = self.native.get_or_insert_with(|| {
                let backend = match graphics {
                    Graphics::Kitty(id) => {
                        StatefulProtocolType::Kitty(StatefulKitty::new(id, false, false))
                    }
                    Graphics::Sixel => StatefulProtocolType::Sixel(Default::default()),
                    Graphics::Iterm2 => StatefulProtocolType::ITerm2(Default::default()),
                };
                Box::new(StatefulProtocol::new(
                    DynamicImage::ImageRgb8(image.clone()),
                    self.font,
                    None,
                    backend,
                ))
            });
            let resize = Resize::Fit(Some(FilterType::Triangle));
            let size = protocol.size_for(resize.clone(), area.as_size());
            frame.render_stateful_widget(
                StatefulImage::new().resize(resize),
                centered(area, size),
                protocol.as_mut(),
            );
            if !protocol
                .last_encoding_result()
                .is_some_and(|result| result.is_err())
            {
                return;
            }
            self.graphics = None;
            self.native = None;
        }
        self.draw_blocks(frame, area, image);
    }

    fn draw_blocks(&mut self, frame: &mut Frame, area: Rect, image: &RgbImage) {
        let (width, height) = (u32::from(self.font.width), u32::from(self.font.height));
        let adjusted_width = image.width() * height;
        let adjusted_height = image.height() * width;
        let cols = u32::from(area.width)
            .min(u32::from(area.height) * adjusted_width / adjusted_height)
            .max(1);
        let rows = u32::from(area.height)
            .min((cols * adjusted_height).div_ceil(adjusted_width))
            .max(1);
        let size = Size::new(cols as u16, rows as u16);
        if self
            .blocks
            .as_ref()
            .is_none_or(|blocks| blocks.size != size)
        {
            let samples = image::imageops::resize(image, cols * 2, rows * 2, FilterType::Triangle);
            let mut cells = Vec::with_capacity((rows * cols) as usize);
            for y in 0..rows {
                for x in 0..cols {
                    let pixels = [(0, 0), (1, 0), (0, 1), (1, 1)]
                        .map(|(dx, dy)| samples.get_pixel(x * 2 + dx, y * 2 + dy).0);
                    let (glyph, fg, bg) = quadrant(pixels);
                    cells.push((
                        glyph,
                        terminal_color(fg, self.truecolor),
                        terminal_color(bg, self.truecolor),
                    ));
                }
            }
            self.blocks = Some(Blocks { size, cells });
        }
        let area = centered(area, size);
        let buffer = frame.buffer_mut();
        if let Some(blocks) = &self.blocks {
            let positions = (area.top()..area.bottom())
                .flat_map(|y| (area.left()..area.right()).map(move |x| (x, y)));
            for (position, &(glyph, fg, bg)) in positions.zip(&blocks.cells) {
                buffer[position].set_symbol(glyph).set_fg(fg).set_bg(bg);
            }
        }
    }
}

fn centered(area: Rect, size: Size) -> Rect {
    let width = area.width.min(size.width);
    let height = area.height.min(size.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

fn distance(a: [u8; 3], b: [u8; 3]) -> u32 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| u32::from(a.abs_diff(b)).pow(2))
        .sum()
}

fn quadrant(pixels: [[u8; 3]; 4]) -> (&'static str, [u8; 3], [u8; 3]) {
    const GLYPHS: [&str; 16] = [
        " ", "▘", "▝", "▀", "▖", "▌", "▞", "▛", "▗", "▚", "▐", "▜", "▄", "▙", "▟", "█",
    ];
    // Approximate four image samples with the two colors a terminal cell can hold.
    let (a, b) = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]
        .into_iter()
        .max_by_key(|&(a, b)| distance(pixels[a], pixels[b]))
        .unwrap();
    if pixels[a] == pixels[b] {
        return (" ", pixels[a], pixels[a]);
    }
    let mut mask = 0;
    let mut counts = [0; 2];
    let mut sums = [[0_u16; 3]; 2];
    for (index, pixel) in pixels.into_iter().enumerate() {
        let group = usize::from(distance(pixel, pixels[b]) < distance(pixel, pixels[a]));
        mask |= group << index;
        counts[group] += 1;
        for (sum, channel) in sums[group].iter_mut().zip(pixel) {
            *sum += u16::from(channel);
        }
    }
    let [bg, fg] = std::array::from_fn(|group| sums[group].map(|sum| (sum / counts[group]) as u8));
    (GLYPHS[mask], fg, bg)
}

fn terminal_color(pixel: [u8; 3], truecolor: bool) -> Color {
    let [r, g, b] = pixel;
    if truecolor {
        return Color::Rgb(r, g, b);
    }
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let components = pixel.map(|channel| {
        let index = CUBE.partition_point(|level| *level < channel).min(5);
        if index > 0 && channel.abs_diff(CUBE[index - 1]) < channel.abs_diff(CUBE[index]) {
            index - 1
        } else {
            index
        }
    });
    let average = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    let gray = ((average.saturating_sub(3)) / 10).min(23) as u8;
    let [r, g, b] = components;
    let cube = components.map(|index| CUBE[index]);
    if distance(pixel, [8 + gray * 10; 3]) < distance(pixel, cube) {
        Color::Indexed(232 + gray)
    } else {
        Color::Indexed((16 + r * 36 + g * 6 + b) as u8)
    }
}

pub(super) struct Loader {
    requests: Sender<String>,
    results: Receiver<(String, Option<RgbImage>)>,
    current: Option<String>,
}

impl Loader {
    pub fn spawn() -> Self {
        let (tx, requests) = mpsc::channel::<String>();
        let (loaded, results) = mpsc::channel();
        thread::spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(3)))
                .build()
                .into();
            for url in &requests {
                let url = requests.try_iter().last().unwrap_or(url);
                let image = download(&agent, &url).ok();
                if loaded.send((url, image)).is_err() {
                    break;
                }
            }
        });
        Self {
            requests: tx,
            results,
            current: None,
        }
    }

    pub fn update(
        &mut self,
        url: Option<&str>,
        image: &mut Option<RgbImage>,
        loading: &mut bool,
    ) -> bool {
        let mut changed = false;
        if self.current.as_deref() != url {
            self.current = url.map(str::to_owned);
            *image = None;
            *loading = url.is_some_and(|url| self.requests.send(url.to_owned()).is_ok());
            changed = true;
        }
        for (url, result) in self.results.try_iter() {
            if self.current.as_deref() == Some(&url) {
                *image = result;
                *loading = false;
                changed = true;
            }
        }
        changed
    }
}

fn spotify_art_url(value: &str) -> Result<Url> {
    let url = Url::parse(value)?;
    ensure!(
        url.scheme() == "https"
            && url.port_or_known_default() == Some(443)
            && url.username().is_empty()
            && url.password().is_none()
            && url
                .host_str()
                .is_some_and(|host| host.ends_with(".scdn.co")),
        "Unexpected Spotify cover URL"
    );
    Ok(url)
}

#[cfg(target_os = "linux")]
pub(super) fn trusted_url(value: &str) -> Option<Url> {
    spotify_art_url(value).ok()
}

fn download(agent: &ureq::Agent, url: &str) -> Result<RgbImage> {
    let url = spotify_art_url(url)?;
    let mut response = agent.get(url.as_str()).call()?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "Cover exceeds its download limit"
    );
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Result<RgbImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode()?;
    let image = if image.width().max(image.height()) > COVER_EDGE {
        image.thumbnail(COVER_EDGE, COVER_EDGE)
    } else {
        image
    };
    Ok(image.into_rgb8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotify_covers_keep_their_aspect_and_validate_the_origin() {
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(RgbImage::from_pixel(800, 400, image::Rgb([17, 29, 47])))
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let cover = decode(&encoded.into_inner()).unwrap();
        assert_eq!(cover.dimensions(), (640, 320));
        assert_eq!(cover.get_pixel(0, 0).0, [17, 29, 47]);
        assert!(spotify_art_url("https://i.scdn.co/image/example").is_ok());
        assert!(spotify_art_url("https://i.scdn.co.example.org/image/example").is_err());
        assert!(spotify_art_url("http://i.scdn.co/image/example").is_err());
    }

    #[test]
    fn terminal_detection_keeps_generic_and_multiplexed_terminals_on_text() {
        assert!(matches!(
            graphics("xterm-kitty", "", false),
            Some(Graphics::Kitty(_))
        ));
        assert!(graphics("xterm-kitty", "", true).is_none());
        assert!(graphics("screen-256color", "WezTerm", false).is_none());
        assert!(graphics("xterm-256color", "", false).is_none());
        assert!(matches!(graphics("foot", "", false), Some(Graphics::Sixel)));
        assert!(matches!(
            graphics("xterm-256color", "WezTerm", false),
            Some(Graphics::Iterm2)
        ));
    }

    #[test]
    fn known_graphics_modes_emit_native_images_inside_the_requested_area() {
        use ratatui::{Terminal, backend::TestBackend};

        let image = RgbImage::from_pixel(120, 120, image::Rgb([17, 29, 47]));
        for (graphics, escape) in [
            (Graphics::Kitty(42), "\x1b_G"),
            (Graphics::Sixel, "\x1bP"),
            (Graphics::Iterm2, "\x1b]1337;File="),
        ] {
            let mut display = Display {
                graphics: Some(graphics),
                ..Display::default()
            };
            let mut terminal = Terminal::new(TestBackend::new(72, 22)).unwrap();
            let area = Rect::new(5, 3, 25, 16);
            let frame = terminal
                .draw(|frame| display.draw(frame, area, &image))
                .unwrap();
            let encoded = frame
                .buffer
                .content()
                .iter()
                .position(|cell| cell.symbol().contains(escape))
                .expect("native image sequence");
            let area_start = Rect::new(11, 8, 12, 6);
            assert_eq!(frame.buffer.pos_of(encoded), (area_start.x, area_start.y));
        }
    }

    #[test]
    fn fallback_preserves_diagonal_shapes_and_uses_gray_palette_for_neutrals() {
        let dark = [18, 18, 18];
        let light = [198, 198, 198];
        let (glyph, fg, bg) = quadrant([light, dark, dark, light]);
        assert!(matches!(glyph, "▚" | "▞"));
        assert!(fg != bg && [dark, light].contains(&fg) && [dark, light].contains(&bg));
        assert_eq!(terminal_color(dark, false), Color::Indexed(233));
    }
}
