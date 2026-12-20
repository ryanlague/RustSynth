mod band;
mod catalog;
mod connected_player;
mod connections;
mod playback;
mod session_song;
mod timing;

use self::{
    band::Band,
    connected_player::Membership,
    playback::{Handoff, Playback},
    session_song::SessionSong,
};
use crate::network::{ConductorStream, Listener};
use protocol::Schedule;
use std::{error::Error, thread, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub(crate) struct Conductor {
    listener: Box<dyn Listener>,
    band: Band,
    song: SessionSong,
    next_song: Option<(SessionSong, Schedule)>,
    epoch: Instant,
    playback: Playback,
    scheduled_handoff: Option<Handoff>,
    next_heartbeat: Instant,
}

impl Conductor {
    pub(crate) fn new(listener: Box<dyn Listener>, song: &str) -> Result<Self> {
        Ok(Self {
            listener,
            song: SessionSong::load(song)?,
            next_song: None,
            epoch: Instant::now(),
            band: Band::default(),
            next_heartbeat: Instant::now(),
            scheduled_handoff: None,
            playback: Playback::Held { offset_us: 0 },
        })
    }

    pub(crate) fn host(
        mut self,
        local_player: ConductorStream,
        should_stop: impl Fn() -> bool,
    ) -> Result<()> {
        self.accept_connection(local_player)?;
        self.update_assignments()?;
        log::info!("Listening on {}", self.listener);
        log::info!("Waiting for a play command.");
        while !should_stop() {
            self.check_connections()?;
            self.accept_pending_connection()?;
            if !self.band.has_local_player() {
                return Err("The local player disconnected".into());
            }
            self.confirm_handoff()?;
            self.report_loop_restart();
            self.apply_song_change()?;
            self.update_assignments()?;
            thread::sleep(crate::config::POLL_INTERVAL);
        }
        self.band.end_session();
        Ok(())
    }
}
