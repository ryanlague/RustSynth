//! Coordinate players, controller requests and scheduled playback in one session.
mod band;
mod catalog;
mod playback;
mod requests;
mod session_song;
mod status;
mod timing;

use self::{
    band::Band,
    playback::{Handoff, Playback},
    session_song::SessionSong,
};
use crate::network::{ConductorStream, Listener};
use protocol::Schedule;

use std::{error::Error, thread, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub(crate) struct Conductor {
    listener: Box<dyn Listener>,
    network: &'static str,

    pub(crate) observer: Option<std::sync::Arc<dyn crate::status::SessionObserver>>,
    band: Band,
    song: SessionSong,
    next_song: Option<session_song::QueuedSong>,
    epoch: Instant,
    playback: Playback,
    scheduled_handoff: Option<Handoff>,
    next_heartbeat: Instant,
}

impl Conductor {
    pub(crate) fn new(
        listener: Box<dyn Listener>,
        song: &str,
        network: &'static str,
    ) -> Result<Self> {
        Ok(Self {
            listener,
            network,

            observer: None,
            song: SessionSong::load(song)?,
            next_song: None,
            epoch: Instant::now(),
            band: Band::default(),
            next_heartbeat: Instant::now(),
            scheduled_handoff: None,
            playback: Playback::Stopped,
        })
    }

    pub(crate) fn host(
        mut self,
        local_player: ConductorStream,
        should_stop: impl Fn() -> bool,
    ) -> Result<()> {
        let session = self.run_session(local_player, should_stop);
        let end = self.band.end_session();
        match session {
            Ok(Some(mut controller)) => {
                controller.set_deadline(Instant::now() + crate::config::CONTROL_TIMEOUT);
                protocol::reply(&mut controller, end)?;
                Ok(())
            }
            Ok(None) => end,
            Err(error) => Err(error),
        }
    }

    /// Return the requesting controller so its reply can include missing acknowledgements.
    fn run_session(
        &mut self,
        local_player: ConductorStream,
        should_stop: impl Fn() -> bool,
    ) -> Result<Option<ConductorStream>> {
        self.accept_connection(local_player)?;
        self.update_assignments()?;
        log::info!("Listening on {}", self.listener);
        log::info!("Waiting for a play command.");
        while !should_stop() {
            self.check_connections()?;
            if let Some(controller) = self.accept_pending_connection()? {
                return Ok(Some(controller));
            }
            if !self.band.has_local_player() {
                return Err("The local player disconnected".into());
            }
            self.confirm_handoff()?;
            self.report_loop_restart();
            self.apply_song_change()?;
            self.update_assignments()?;

            if let Some(observer) = &self.observer {
                let outgoing = self
                    .scheduled_handoff
                    .as_ref()
                    .and_then(|handoff| handoff.outgoing.as_deref());
                observer.transport(
                    outgoing.unwrap_or(&self.song.name),
                    outgoing
                        .map(|_| self.song.name.as_str())
                        .or_else(|| self.next_song.as_ref().map(|next| next.song.name.as_str())),
                    self.scheduled_handoff.is_some(),
                );
            }
            thread::sleep(crate::config::POLL_INTERVAL);
        }
        Ok(None)
    }
}

#[cfg(test)]
mod session_tests;
