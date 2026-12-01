use anyhow::Result;

use crate::cli::{RepeatMode, Switch};

/// Provider-neutral user intent. Provider adapters translate it to their engine.
pub enum PlaybackCommand {
    Status,
    Now { json: bool },
    Play(Option<String>),
    Pause,
    Next,
    Previous,
    Seek { seconds: u64 },
    Volume(u8),
    Queue { limit: u32 },
    Enqueue(String),
    Shuffle(Switch),
    Repeat(RepeatMode),
    Activate,
}

pub struct Capabilities {
    pub playback: bool,
    pub queue: bool,
    pub search: bool,
    pub library: bool,
    pub lossless_engine: bool,
}

pub trait MusicProvider {
    fn id(&self) -> &'static str;
    fn capabilities(&self) -> Capabilities;
    fn execute(&self, command: PlaybackCommand) -> Result<()>;
}
