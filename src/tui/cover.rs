use std::{
    io::{Cursor, Read},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

use anyhow::{Result, ensure};
use image::{ImageReader, Limits, RgbImage};
use url::Url;

const MAX_BYTES: u64 = 1_048_576;
const MAX_DIMENSION: u32 = 1536;
const THUMBNAIL: u32 = 96;

pub(super) fn truecolor() -> bool {
    std::env::var("COLORTERM").is_ok_and(|value| matches!(value.as_str(), "truecolor" | "24bit"))
        || std::env::var("TERM").is_ok_and(|value| value.ends_with("-direct"))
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
    Ok(reader.decode()?.thumbnail(THUMBNAIL, THUMBNAIL).to_rgb8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotify_covers_keep_their_aspect_and_validate_the_origin() {
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(RgbImage::from_pixel(120, 60, image::Rgb([17, 29, 47])))
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let cover = decode(&encoded.into_inner()).unwrap();
        assert_eq!(cover.dimensions(), (96, 48));
        assert_eq!(cover.get_pixel(0, 0).0, [17, 29, 47]);
        assert!(spotify_art_url("https://i.scdn.co/image/example").is_ok());
        assert!(spotify_art_url("https://i.scdn.co.example.org/image/example").is_err());
        assert!(spotify_art_url("http://i.scdn.co/image/example").is_err());
    }
}
