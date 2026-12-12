mod connected_player;
mod connections;
mod handoff_policy;
mod playback;
mod session_song;

pub(crate) use handoff_policy::HandoffPolicy;

use self::{
    connected_player::ConnectedPlayer,
    playback::{Handoff, Playback},
    session_song::SessionSong,
};
use crate::network::{Listener, Stream};
use crate::{assignment::Assignment, character::CharacterName};
use protocol::LOCAL_PLAYER_ID;
use std::{
    error::Error,
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub(crate) struct Conductor {
    listener: Box<dyn Listener>,
    players: Vec<ConnectedPlayer>,
    song: SessionSong,
    next_song: Option<SessionSong>,
    epoch: Instant,
    handoff_policy: HandoffPolicy,
    playback: Playback,
    // A connected player becomes active only after audio confirms the handoff.
    active_ids: Vec<u8>,
    names: std::collections::BTreeMap<u8, CharacterName>,
    scheduled_handoff: Option<Handoff>,
    needs_assignment: bool,
    next_heartbeat: Instant,
}

impl Conductor {
    pub(crate) fn new(
        listener: Box<dyn Listener>,
        handoff_policy: HandoffPolicy,
        song: &str,
    ) -> Result<Self> {
        Ok(Self {
            listener,
            handoff_policy,
            song: SessionSong::load(song)?,
            next_song: None,
            epoch: Instant::now(),
            players: Vec::new(),
            active_ids: Vec::new(),
            names: Default::default(),
            next_heartbeat: Instant::now(),
            scheduled_handoff: None,
            playback: Playback::Held { offset_us: 0 },
            needs_assignment: false,
        })
    }

    pub(crate) fn host(
        mut self,
        local_player: Stream,
        should_stop: impl Fn() -> bool,
    ) -> Result<()> {
        self.accept_connection(local_player)?;
        self.update_assignments()?;
        log::info!("Listening on {}", self.listener);
        log::info!("Waiting for a play command.");
        while !should_stop() {
            self.check_connections()?;
            self.accept_pending_connection()?;
            if !self
                .players
                .iter()
                .any(|player| player.id == LOCAL_PLAYER_ID)
            {
                return Err("The local player disconnected".into());
            }
            self.confirm_handoff()?;
            self.report_loop_restart();
            self.apply_song_change()?;
            self.update_assignments()?;
            thread::sleep(Duration::from_millis(10));
        }
        for player in &mut self.players {
            if let Err(error) = player.end_session() {
                log::warn!("{} disconnected during shutdown: {error}", player.name);
            }
        }
        Ok(())
    }

    fn update_assignments(&mut self) -> Result<()> {
        if self.scheduled_handoff.is_some() || !self.needs_assignment {
            return Ok(());
        }
        self.prepare_until_ready()?;
        if self.playback.start_us().is_some() {
            self.schedule_playback(None, None)?;
        }
        Ok(())
    }

    fn prepare_until_ready(&mut self) -> Result<()> {
        while self.needs_assignment {
            self.needs_assignment = false;
            self.prepare_assignments()?;
        }
        Ok(())
    }

    fn prepare_assignments(&mut self) -> Result<()> {
        let requests: Vec<_> = self
            .players
            .iter()
            .map(|player| (player.id, player.name.character.preferred_family()))
            .collect();
        let parts = Assignment::distribute(&self.song.tracks, &requests)?;
        log::info!("Preparing track assignments.");
        log::info!(
            "\n{}",
            crate::assignment_log::table(&self.song.score, &parts, |id| {
                let player = self
                    .players
                    .iter()
                    .find(|player| player.id == id)
                    .expect("assigned player is connected");
                player.name
            })
        );
        let mut assignments = parts.into_iter();
        self.contact_players("assignment", |player| {
            let part = assignments
                .next()
                .expect("one assignment per connected player");
            debug_assert_eq!(part.player_id, player.id);
            player.assign_tracks(part.track_ids)
        })
    }
}
