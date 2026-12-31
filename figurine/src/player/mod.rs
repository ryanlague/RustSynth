//! Play the parts assigned by the conductor on this device.
mod audio;
mod renderer;
mod session;

pub(crate) use session::PlayerSession;

use crate::{
    output::{OpenOutput, Speakers},
    status::{SessionObserver, StatusFeed},
};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Devices {
    pub volume: crate::volume::Volume,
    pub automatic: bool,
    pub recovery: Arc<std::sync::Mutex<Option<protocol::BandState>>>,
    pub audio: OpenOutput,
    pub status: StatusFeed,
    pub observer: Option<Arc<dyn SessionObserver>>,
}

impl Default for Devices {
    fn default() -> Self {
        Self {
            automatic: false,
            volume: Default::default(),
            recovery: Default::default(),
            audio: Arc::new(Speakers::open),
            status: StatusFeed::default(),
            observer: None,
        }
    }
}
