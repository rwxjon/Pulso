use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::catalog::clean;
use anyhow::{Context, Result};

#[cfg(target_os = "linux")]
use {
    crate::catalog::MediaItem,
    anyhow::ensure,
    libpulse_binding::{
        def::BufferAttr,
        sample::{Format, Spec},
        stream::Direction,
    },
    libpulse_simple_binding::Simple,
    std::{
        fs::File,
        io,
        sync::mpsc::{self, Sender},
        time::{Duration, Instant},
    },
    symphonia::{
        core::{
            audio::SampleBuffer,
            codecs::{CODEC_TYPE_FLAC, CODEC_TYPE_MP3, CODEC_TYPE_VORBIS, Decoder, DecoderOptions},
            errors::Error,
            formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
            io::{MediaSourceStream, MediaSourceStreamOptions},
            meta::{MetadataOptions, MetadataRevision, StandardTagKey},
            probe::Hint,
        },
        default::{get_codecs, get_probe},
    },
    tokio::{sync::mpsc as async_mpsc, task::JoinHandle},
};

pub const WAVEFORM_BARS: usize = 16;
pub const WAVEFORM_MAX: u8 = 24;
pub type Waveform = [u8; WAVEFORM_BARS];

pub struct Entry {
    pub path: PathBuf,
    pub directory: bool,
}

impl Entry {
    pub fn label(&self) -> String {
        self.path.file_name().map_or_else(
            || clean(&self.path.to_string_lossy()),
            |name| clean(&name.to_string_lossy()),
        )
    }
}

pub fn read_folder(path: &Path) -> Result<(PathBuf, Vec<Entry>)> {
    let path = path.canonicalize().context("Could not open this folder")?;
    let mut entries = Vec::new();
    for entry in fs::read_dir(&path).context("Could not list this folder")? {
        let Ok(entry) = entry else { continue };
        let item = entry.path();
        let Ok(kind) = entry.file_type().and_then(|kind| {
            if kind.is_symlink() {
                item.metadata().map(|metadata| metadata.file_type())
            } else {
                Ok(kind)
            }
        }) else {
            continue;
        };
        if kind.is_dir()
            || (kind.is_file()
                && item.extension().is_some_and(|ext| {
                    ["flac", "mp3", "ogg", "oga"]
                        .iter()
                        .any(|supported| ext.eq_ignore_ascii_case(supported))
                }))
        {
            entries.push(Entry {
                path: item,
                directory: kind.is_dir(),
            });
        }
    }
    entries.sort_by_cached_key(|entry| {
        (
            !entry.directory,
            entry.label().to_lowercase(),
            entry.path.clone(),
        )
    });
    Ok((path, entries))
}

#[cfg(target_os = "linux")]
#[derive(Clone)]
pub struct Track {
    pub item: MediaItem,
    pub bit_depth: Option<u32>,
    pub sample_rate: u32,
    pub codec: &'static str,
}

pub enum Update {
    #[cfg(target_os = "linux")]
    State {
        track: Box<Track>,
        playing: bool,
        ended: bool,
        position_ms: u64,
        volume: u64,
    },
    #[cfg(target_os = "linux")]
    Waveform(Waveform),
    Error(String),
}

#[cfg(target_os = "linux")]
pub enum Control {
    Play,
    Pause,
    Seek(u64),
    Volume(u64),
    ShowWaveform(bool),
    Stop,
}

#[cfg(target_os = "linux")]
pub struct Handle {
    tx: Sender<Control>,
    pub rx: async_mpsc::UnboundedReceiver<Update>,
    task: JoinHandle<()>,
}

#[cfg(target_os = "linux")]
impl Handle {
    pub fn start(path: PathBuf, volume: u64, show_waveform: bool) -> Self {
        let (tx, requests) = mpsc::channel();
        let (updates, rx) = async_mpsc::unbounded_channel();
        let task = tokio::task::spawn_blocking(move || {
            let result = (|| {
                let mut playback = Playback::open(&path, volume)?;
                playback.run(&requests, &updates, show_waveform)
            })();
            if let Err(error) = result {
                let _ = updates.send(Update::Error(format!("{error:#}")));
            }
        });
        Self { tx, rx, task }
    }

    pub fn send(&self, control: Control) {
        let _ = self.tx.send(control);
    }

    pub async fn stop(self) {
        self.send(Control::Stop);
        let _ = self.task.await;
    }
}

#[cfg(target_os = "linux")]
struct AudioFile {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track: Track,
    track_id: u32,
    channels: u8,
    total_frames: Option<u64>,
    start_ts: u64,
    samples: Option<SampleBuffer<i32>>,
    sample_offset: usize,
    frame: u64,
    seek_target: Option<u64>,
}

#[cfg(target_os = "linux")]
impl AudioFile {
    fn open(path: &Path) -> Result<Self> {
        ensure!(path.metadata()?.is_file(), "Choose a regular audio file");
        let file = File::open(path).context("Could not open this audio file")?;
        let source = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
            hint.with_extension(&ext.to_ascii_lowercase());
        }
        let mut probed = get_probe()
            .format(
                &hint,
                source,
                &FormatOptions {
                    enable_gapless: true,
                    ..FormatOptions::default()
                },
                &MetadataOptions::default(),
            )
            .context("Could not read the audio file")?;
        let stream = probed
            .format
            .tracks()
            .iter()
            .find(|track| {
                matches!(
                    track.codec_params.codec,
                    CODEC_TYPE_FLAC | CODEC_TYPE_MP3 | CODEC_TYPE_VORBIS
                )
            })
            .context("Choose a FLAC, MP3, or Ogg Vorbis file")?;
        let params = &stream.codec_params;
        let codec = match params.codec {
            CODEC_TYPE_FLAC => "FLAC",
            CODEC_TYPE_MP3 => "MP3",
            _ => "OGG VORBIS",
        };
        let sample_rate = params
            .sample_rate
            .filter(|rate| *rate > 0)
            .context("Missing audio sample rate")?;
        let channels = params
            .channels
            .map(|channels| channels.count())
            .context("Missing audio channel layout")?;
        ensure!(
            (1..=2).contains(&channels),
            "Pulso currently supports mono and stereo local audio"
        );
        let total_frames = params.n_frames;
        let bit_depth = (codec == "FLAC")
            .then_some(params.bits_per_sample)
            .flatten();
        let start_ts = params.start_ts;
        let track_id = stream.id;
        let decoder = get_codecs().make(params, &DecoderOptions::default())?;

        let mut item = MediaItem {
            uri: url::Url::from_file_path(path)
                .map_err(|()| anyhow::anyhow!("Could not resolve the audio file path"))?
                .into(),
            title: path
                .file_stem()
                .map(|name| clean(&name.to_string_lossy()))
                .unwrap_or_default(),
            kind: "local".into(),
            duration_ms: total_frames.map_or(0, |frames| millis(frames, sample_rate)),
            ..MediaItem::default()
        };
        if let Some(mut metadata) = probed.metadata.get()
            && let Some(revision) = metadata.skip_to_latest()
        {
            apply_metadata(&mut item, revision);
        }
        if let Some(revision) = probed.format.metadata().skip_to_latest() {
            apply_metadata(&mut item, revision);
        }
        Ok(Self {
            format: probed.format,
            decoder,
            track: Track {
                item,
                bit_depth,
                sample_rate,
                codec,
            },
            track_id,
            channels: channels as u8,
            total_frames,
            start_ts,
            samples: None,
            sample_offset: 0,
            frame: 0,
            seek_target: None,
        })
    }

    fn seek(&mut self, frame: u64) -> Result<()> {
        let frame = self
            .total_frames
            .map_or(frame, |end| frame.min(end.saturating_sub(1)));
        let position = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::TimeStamp {
                    ts: frame.saturating_add(self.start_ts),
                    track_id: self.track_id,
                },
            )
            .context("Could not seek in this audio file")?;
        self.decoder.reset();
        self.frame = position.required_ts.saturating_sub(self.start_ts);
        self.seek_target = Some(position.required_ts);
        self.sample_offset = self.samples.as_ref().map_or(0, |samples| samples.len());
        Ok(())
    }

    fn step(&mut self, pcm: &mut Vec<u8>, volume: u64) -> Result<bool> {
        let channels = usize::from(self.channels);
        loop {
            if let Some(buffer) = &self.samples
                && self.sample_offset < buffer.len()
            {
                let end = (self.sample_offset + 1024 * channels).min(buffer.len());
                pcm.clear();
                for &sample in &buffer.samples()[self.sample_offset..end] {
                    let scaled = if volume == 100 {
                        sample
                    } else {
                        (i64::from(sample) * volume as i64 / 100) as i32
                    };
                    pcm.extend_from_slice(&scaled.to_le_bytes());
                }
                self.frame += ((end - self.sample_offset) / channels) as u64;
                self.sample_offset = end;
                return Ok(true);
            }
            let packet = match self.format.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(error)) if error.kind() == io::ErrorKind::UnexpectedEof => {
                    ensure!(
                        self.track.codec != "FLAC"
                            || self.total_frames.is_none_or(|frames| self.frame >= frames),
                        "The FLAC file ended before its declared duration"
                    );
                    return Ok(false);
                }
                Err(error) => return Err(error).context("Could not read the next audio packet"),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let decoded = self
                .decoder
                .decode(&packet)
                .context("Could not decode this audio packet")?;
            ensure!(
                decoded.spec().rate == self.track.sample_rate
                    && decoded.spec().channels.count() == channels,
                "The local file changed audio format during playback"
            );
            let buffer = self.samples.get_or_insert_with(|| {
                SampleBuffer::new(decoded.capacity() as u64, *decoded.spec())
            });
            if buffer.capacity() < decoded.capacity() * channels {
                *buffer = SampleBuffer::new(decoded.capacity() as u64, *decoded.spec());
            }
            buffer.copy_interleaved_ref(decoded);
            let frames = buffer.len() / channels;
            let skip = self.seek_target.map_or(0, |target| {
                target.saturating_sub(packet.ts()).min(frames as u64) as usize
            });
            self.sample_offset = skip * channels;
            if skip < frames {
                self.seek_target = None;
                self.frame = packet
                    .ts()
                    .saturating_add(skip as u64)
                    .saturating_sub(self.start_ts);
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn apply_metadata(item: &mut MediaItem, revision: &MetadataRevision) {
    for tag in revision.tags() {
        let value = clean(&tag.value.to_string());
        if !value.is_empty() {
            match tag.std_key {
                Some(StandardTagKey::TrackTitle) => item.title = value,
                Some(StandardTagKey::Artist) => item.artist = value,
                Some(StandardTagKey::Album) => item.album = value,
                _ => {}
            }
        }
    }
}

#[cfg(target_os = "linux")]
struct Playback {
    file: AudioFile,
    output: Simple,
    playing: bool,
    ended: bool,
    volume: u64,
    pcm: Vec<u8>,
}

#[cfg(target_os = "linux")]
impl Playback {
    fn open(path: &Path, volume: u64) -> Result<Self> {
        let file = AudioFile::open(path)?;
        let spec = Spec {
            format: Format::S32le,
            channels: file.channels,
            rate: file.track.sample_rate,
        };
        ensure!(
            spec.is_valid(),
            "PulseAudio does not support this local audio format"
        );
        let attr = BufferAttr {
            maxlength: u32::MAX,
            tlength: spec.rate * u32::from(spec.channels) * 4 / 10,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: u32::MAX,
        };
        let output = Simple::new(
            None,
            "Pulso",
            Direction::Playback,
            None,
            "Local audio",
            &spec,
            None,
            Some(&attr),
        )
        .context("Could not open the default PulseAudio or PipeWire output")?;
        Ok(Self {
            file,
            output,
            playing: true,
            ended: false,
            volume: volume.min(100),
            pcm: Vec::new(),
        })
    }

    fn audible_frame(&self) -> u64 {
        if self.file.frame == 0 {
            return 0;
        }
        let latency = self.output.get_latency().map_or(0, |latency| latency.0);
        self.file.frame.saturating_sub(
            latency.saturating_mul(u64::from(self.file.track.sample_rate)) / 1_000_000,
        )
    }

    fn emit(&self, events: &async_mpsc::UnboundedSender<Update>) {
        let position = if self.playing {
            self.audible_frame()
        } else {
            self.file.frame
        };
        let _ = events.send(Update::State {
            track: Box::new(self.file.track.clone()),
            playing: self.playing,
            ended: self.ended,
            position_ms: millis(position, self.file.track.sample_rate),
            volume: self.volume,
        });
    }

    fn run(
        &mut self,
        requests: &mpsc::Receiver<Control>,
        events: &async_mpsc::UnboundedSender<Update>,
        mut show_waveform: bool,
    ) -> Result<()> {
        self.emit(events);
        let mut last_update = Instant::now();
        let mut last_waveform = last_update;
        loop {
            let request = if self.playing {
                requests.try_recv()
            } else {
                requests
                    .recv()
                    .map_err(|_| mpsc::TryRecvError::Disconnected)
            };
            match request {
                Ok(Control::Stop) | Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                Ok(Control::ShowWaveform(show)) => show_waveform = show,
                Ok(control) => {
                    match control {
                        Control::Play => {
                            if self.ended {
                                self.file.seek(0)?;
                            }
                            self.ended = false;
                            self.playing = true;
                        }
                        Control::Pause if self.playing => {
                            let frame = self.audible_frame();
                            self.output
                                .flush()
                                .context("Could not pause the audio output")?;
                            self.file.seek(frame)?;
                            self.playing = false;
                        }
                        Control::Seek(ms) => {
                            self.output
                                .flush()
                                .context("Could not seek the audio output")?;
                            self.file.seek(
                                ms.saturating_mul(u64::from(self.file.track.sample_rate)) / 1000,
                            )?;
                            self.ended = false;
                        }
                        Control::Volume(volume) => self.volume = volume.min(100),
                        _ => {}
                    }
                    self.emit(events);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if self.file.step(&mut self.pcm, self.volume)? {
                        self.output
                            .write(&self.pcm)
                            .context("Could not write to the audio output")?;
                        if show_waveform && last_waveform.elapsed() >= Duration::from_millis(100) {
                            let _ = events.send(Update::Waveform(waveform(&self.pcm)));
                            last_waveform = Instant::now();
                        }
                        if last_update.elapsed() >= Duration::from_millis(300) {
                            self.emit(events);
                            last_update = Instant::now();
                        }
                    } else {
                        self.output
                            .drain()
                            .context("Could not finish the local audio output")?;
                        self.playing = false;
                        self.ended = true;
                        self.emit(events);
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn waveform(pcm: &[u8]) -> Waveform {
    let sample_count = pcm.len() / 4;
    std::array::from_fn(|bar| {
        let start = 4 * (bar * sample_count / WAVEFORM_BARS);
        let end = 4 * ((bar + 1) * sample_count / WAVEFORM_BARS);
        let peak = pcm[start..end]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| i32::from_le_bytes(*bytes).unsigned_abs())
            .max()
            .unwrap_or(0);
        ((peak as f32 / 2_147_483_648.0).sqrt() * f32::from(WAVEFORM_MAX)).round() as u8
    })
}

#[cfg(target_os = "linux")]
fn millis(frames: u64, rate: u32) -> u64 {
    frames.saturating_mul(1000) / u64::from(rate)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn waveform_preserves_silence_and_both_signed_peaks() {
        let mut samples = [0_i32; WAVEFORM_BARS];
        samples[2] = i32::MIN;
        samples[9] = i32::MAX;
        let pcm: Vec<_> = samples.into_iter().flat_map(i32::to_le_bytes).collect();
        let mut expected = [0; WAVEFORM_BARS];
        expected[2] = WAVEFORM_MAX;
        expected[9] = WAVEFORM_MAX;
        assert_eq!(waveform(&pcm), expected);
    }

    #[test]
    fn decodes_twenty_four_bit_samples_and_seeks_without_output() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/local-24bit.flac");
        let mut flac = AudioFile::open(&path).unwrap();
        assert_eq!(flac.track.bit_depth, Some(24));
        assert_eq!(flac.track.sample_rate, 48_000);
        assert_eq!(flac.track.item.title, "Pulso PCM fixture");
        assert_eq!(flac.track.item.artist, "Pulso tests");
        let expected = [
            -8_388_608_i32,
            8_388_607,
            -3,
            5,
            0,
            0,
            4_194_304,
            -4_194_304,
        ];
        let pcm_at_full_volume = |samples: &[i32]| {
            samples
                .iter()
                .flat_map(|sample| (sample << 8).to_le_bytes())
                .collect::<Vec<_>>()
        };
        let mut pcm = Vec::new();
        assert!(flac.step(&mut pcm, 100).unwrap());
        assert_eq!(&pcm[..32], pcm_at_full_volume(&expected));
        assert!(!flac.step(&mut pcm, 100).unwrap());
        flac.seek(1).unwrap();
        assert!(flac.step(&mut pcm, 100).unwrap());
        assert_eq!(&pcm[..24], pcm_at_full_volume(&expected[2..]));
        assert_eq!(flac.frame, 512);
    }

    #[test]
    fn decodes_lossy_formats_and_reads_tags_without_output() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for (file, title, codec) in [
            ("local-test.mp3", "Pulso MP3 fixture", "MP3"),
            ("local-test.ogg", "Pulso Vorbis fixture", "OGG VORBIS"),
        ] {
            let mut audio = AudioFile::open(&fixtures.join(file)).unwrap();
            assert_eq!(audio.track.item.title, title);
            assert_eq!(audio.track.item.artist, "Pulso tests");
            assert_eq!(audio.track.codec, codec);
            assert_eq!(audio.track.sample_rate, 44_100);
            assert_eq!(audio.track.bit_depth, None);
            let mut pcm = Vec::new();
            assert!(audio.step(&mut pcm, 100).unwrap());
            assert!(!pcm.is_empty());
            let target = 22_050;
            audio.seek(target).unwrap();
            assert!(audio.step(&mut pcm, 100).unwrap());
            assert!(!pcm.is_empty());
            assert!(audio.frame > target);
        }
    }

    #[test]
    fn scans_supported_extensions_without_following_directories_recursively() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("Album")).unwrap();
        fs::write(temp.path().join("Track.FLAC"), []).unwrap();
        fs::write(temp.path().join("MP3.MP3"), []).unwrap();
        fs::write(temp.path().join("Vorbis.OGG"), []).unwrap();
        fs::write(temp.path().join("Cover.png"), []).unwrap();
        fs::write(temp.path().join("Album/Hidden.flac"), []).unwrap();
        let (_, entries) = read_folder(temp.path()).unwrap();
        assert_eq!(entries.len(), 4);
        assert!(entries[0].directory);
        assert_eq!(entries[1].label(), "MP3.MP3");
        assert_eq!(entries[2].label(), "Track.FLAC");
        assert_eq!(entries[3].label(), "Vorbis.OGG");
    }
}
