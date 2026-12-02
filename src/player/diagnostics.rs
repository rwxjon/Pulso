use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use log::{Level, LevelFilter, Log, Metadata, Record};

const RECENT_WINDOW: Duration = Duration::from_secs(60);
const AUDIO_KEY: &str = "librespot_core::audio_key";
const PLAYBACK: &str = "librespot_playback::player";

static SPOTIFY: Diagnostics = Diagnostics::new();

pub(super) fn install() {
    if log::set_logger(&SPOTIFY).is_ok() {
        log::set_max_level(LevelFilter::Warn);
    }
}

pub(super) fn reset() {
    if let Ok(mut recent) = SPOTIFY.recent.lock() {
        *recent = None;
    }
}

pub(super) fn failure_message() -> &'static str {
    SPOTIFY.take().map_or(
        "Pulso could not load this Spotify track. Try another Spotify track or check a FLAC in Local files (7).",
        Issue::message,
    )
}

// Librespot exposes an untyped Unavailable event. Keep only a finite set of
// diagnostic categories in memory. Never print or store upstream log messages.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Issue {
    FormatUnavailable,
    FetchFailed,
    KeyTimedOut,
    KeyRefused,
    RestrictedKey,
}

impl Issue {
    fn from_record(target: &str, message: &str) -> Option<Self> {
        match (target, message) {
            (AUDIO_KEY, "error audio key 0 1") => Some(Self::RestrictedKey),
            (AUDIO_KEY, "Audio key response timeout") => Some(Self::KeyTimedOut),
            (AUDIO_KEY, message) if message.starts_with("error audio key ") => {
                Some(Self::KeyRefused)
            }
            (PLAYBACK, message) if message.starts_with("Unable to load encrypted file:") => {
                Some(Self::FetchFailed)
            }
            (PLAYBACK, message)
                if message.ends_with(" is not available in any supported format") =>
            {
                Some(Self::FormatUnavailable)
            }
            _ => None,
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::RestrictedKey => {
                "Spotify refused the audio key (0 1). This can be an account restriction in librespot. Local files still play in Local files."
            }
            Self::KeyRefused => {
                "Spotify refused the audio key. Try a different Spotify track to check whether the problem affects the whole account."
            }
            Self::KeyTimedOut => {
                "Spotify did not return the audio key in time. Check your connection and retry the track."
            }
            Self::FetchFailed => {
                "Pulso could not fetch the Spotify stream. Check your connection and retry the track."
            }
            Self::FormatUnavailable => {
                "Spotify did not offer a supported audio format for this track. Try another track."
            }
        }
    }
}

struct Diagnostics {
    recent: Mutex<Option<(Instant, Issue)>>,
}

impl Diagnostics {
    const fn new() -> Self {
        Self {
            recent: Mutex::new(None),
        }
    }

    fn note(&self, issue: Issue) {
        if let Ok(mut recent) = self.recent.lock()
            && recent
                .is_none_or(|(time, previous)| time.elapsed() > RECENT_WINDOW || issue >= previous)
        {
            *recent = Some((Instant::now(), issue));
        }
    }

    fn take(&self) -> Option<Issue> {
        self.recent
            .lock()
            .ok()?
            .take()
            .filter(|(time, _)| time.elapsed() <= RECENT_WINDOW)
            .map(|(_, issue)| issue)
    }
}

impl Log for Diagnostics {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Warn && matches!(metadata.target(), AUDIO_KEY | PLAYBACK)
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata())
            && let Some(issue) = Issue::from_record(record.target(), &record.args().to_string())
        {
            self.note(issue);
        }
    }

    fn flush(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_audio_diagnostics_are_kept() {
        assert_eq!(
            Issue::from_record(AUDIO_KEY, "error audio key 0 1"),
            Some(Issue::RestrictedKey)
        );
        assert_eq!(
            Issue::from_record("other::module", "error audio key 0 1"),
            None
        );
        let source = Diagnostics::new();
        source.note(Issue::RestrictedKey);
        source.note(Issue::FetchFailed);
        assert_eq!(source.take(), Some(Issue::RestrictedKey));
        assert_eq!(source.take(), None);
    }
}
