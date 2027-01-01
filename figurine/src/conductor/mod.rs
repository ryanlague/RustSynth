//! Coordinate players, controller requests and scheduled playback in one session.
mod band;
mod catalog;
mod leadership;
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
    pub(crate) volume: protocol::volume::BandVolume,
    announcement: leadership::Announcement,
    transfer: Option<leadership::Transfer>,
    band: Band,
    song: SessionSong,
    next_song: Option<session_song::QueuedSong>,
    epoch: Instant,
    playback: Playback,
    scheduled_handoff: Option<Handoff>,
    next_heartbeat: Instant,
    next_content_check: Instant,
}

impl Conductor {
    pub(crate) fn new(
        listener: Box<dyn Listener>,
        song: &str,
        tempo: u8,
        network: &'static str,
        owner: Option<engine::character::Character>,
    ) -> Result<Self> {
        let tempo = protocol::transport::TempoPercent::new(tempo)?;
        let mut session = SessionSong::load(
            song,
            owner.map(|character| (protocol::LOCAL_PLAYER_ID, character)),
        )?;
        session.check_tempo(tempo.value())?;
        session.tempo.set_percent(tempo.value());
        Ok(Self {
            listener,
            network,

            observer: None,
            volume: Default::default(),
            song: session,
            next_song: None,
            epoch: Instant::now(),
            announcement: leadership::Announcement::new(song, tempo, owner),
            transfer: None,
            band: Band::default(),
            next_heartbeat: Instant::now(),
            next_content_check: Instant::now(),
            scheduled_handoff: None,
            playback: Playback::Stopped,
        })
    }

    #[cfg(test)]
    fn for_test(listener: Box<dyn Listener>) -> Self {
        Self::new(
            listener,
            "hey_jude",
            crate::config::DEFAULT_TEMPO_PERCENT,
            "existing",
            None,
        )
        .unwrap()
    }

    pub(crate) fn host(
        mut self,
        local_player: ConductorStream,
        should_stop: impl FnMut() -> bool,
    ) -> Result<()> {
        let session = self.run_session(local_player, should_stop);
        let end = if matches!(session, Ok(Some(_))) {
            self.band.end_session()
        } else {
            self.band.rediscover()
        };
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
        mut should_stop: impl FnMut() -> bool,
    ) -> Result<Option<ConductorStream>> {
        self.accept_connection(local_player)?;
        self.update_assignments()?;
        log::info!("Listening on {}", self.listener);
        log::info!("Waiting for a play command.");
        while !should_stop() {
            self.check_connections()?;
            if !self.band.has_local_player() {
                return Err("The local player disconnected".into());
            }
            self.confirm_handoff()?;
            self.refresh_leadership()?;
            // Resolve departures before a new connection can reuse a player ID.
            if let Some(controller) = self.accept_pending_connection()? {
                return Ok(Some(controller));
            }
            self.report_loop_restart();
            self.apply_song_change()?;
            self.check_content()?;
            self.update_assignments()?;

            if let Some(observer) = &self.observer {
                let outgoing = self
                    .scheduled_handoff
                    .as_ref()
                    .and_then(|handoff| handoff.outgoing.as_ref().map(|song| song.name.as_str()));
                observer.transport(
                    outgoing.unwrap_or(&self.song.name),
                    outgoing
                        .map(|_| self.song.name.as_str())
                        .or_else(|| self.next_song.as_ref().map(|next| next.song.name.as_str())),
                    self.scheduled_handoff.is_some() || self.transfer.is_some(),
                    self.owner(),
                );
            }
            thread::sleep(crate::config::POLL_INTERVAL);
        }
        Ok(None)
    }
}

#[cfg(test)]
mod session_tests;
