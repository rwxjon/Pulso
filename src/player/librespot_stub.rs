//! Stand-in for the embedded librespot engine on Linux builds without the
//! `librespot` feature. It has the same surface as `librespot::NativePlayer`
//! but can never be constructed, so the audio worker compiles unchanged and
//! every librespot branch is unreachable.

use std::{convert::Infallible, sync::mpsc::Sender};

use anyhow::{Result, bail};
use serde_json::Value;
use tokio::{sync::mpsc as async_mpsc, task::JoinHandle as Task};

use super::Event;
use crate::config::Config;

pub(super) struct Session(Infallible);

impl Session {
    pub(super) fn is_invalid(&self) -> bool {
        match self.0 {}
    }
}

pub(super) struct NativePlayer {
    pub(super) session: Session,
    pub(super) task: Task<()>,
    pub(super) audio_events: async_mpsc::UnboundedReceiver<Infallible>,
    pub(super) state: Value,
}

impl NativePlayer {
    pub(super) async fn connect(
        _config: Config,
        _token: Option<String>,
        _events: Sender<Event>,
    ) -> Result<Self> {
        bail!("This build does not include librespot. Rebuild with --features librespot.")
    }

    pub(super) fn command(&mut self, _input: Value, _events: &Sender<Event>) -> Result<()> {
        match self.session.0 {}
    }

    pub(super) fn event(&mut self, event: Infallible, _events: &Sender<Event>) {
        match event {}
    }

    pub(super) async fn close(self) {
        match self.session.0 {}
    }
}
