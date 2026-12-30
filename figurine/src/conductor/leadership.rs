//! Musical leadership belongs to a player. The listener stays on the same host.
use super::{Conductor, Result, band::Membership};

/// Publish only confirmed song and tempo changes. Leadership can move mid-handoff.
pub(super) struct Announcement {
    revision: u64,
    pub state: protocol::BandState,
}

impl Announcement {
    pub fn new(song: &str) -> Result<Self> {
        Ok(Self {
            revision: 1,
            state: protocol::BandState {
                leader: protocol::LOCAL_PLAYER_ID,
                song: song.to_owned(),
                tempo: protocol::transport::TempoPercent::new(
                    crate::config::DEFAULT_TEMPO_PERCENT,
                )?,
                stopped: true,
            },
        })
    }
    pub fn invalidate(&mut self) {
        self.revision += 1;
    }
}
impl Conductor {
    fn eligible(&self, id: u8) -> bool {
        self.band
            .players
            .iter()
            .any(|p| p.id == id && !p.leave_requested && p.membership != Membership::Leaving)
    }

    pub(super) fn transfer_leadership(&mut self, id: u8) -> Result<()> {
        if !self.eligible(self.announcement.state.leader) {
            return Err("Waiting for leadership recovery".into());
        }
        if !self.eligible(id) {
            return Err(format!("Player {id} is not connected").into());
        }
        if self.announcement.state.leader != id {
            self.announcement.state.leader = id;
            self.announcement.invalidate();
            log::info!("Player {id} is now conductor.");
        }
        Ok(())
    }

    pub(super) fn refresh_leadership(&mut self) -> Result<()> {
        if !self.eligible(self.announcement.state.leader) {
            self.next_song = None;
            if !self.stop_on_leader_loss()? {
                return Ok(());
            }

            self.announcement.state.leader = protocol::LOCAL_PLAYER_ID;
            self.announcement.invalidate();
            log::info!("Conductor left. Local player elected. Playback reset.");
        }
        let announcement = &mut self.announcement;
        let state = &mut announcement.state;
        if self.scheduled_handoff.is_none() {
            let stopped = matches!(self.playback, super::Playback::Stopped);
            let percent = self.song.tempo.percent();
            if state.stopped != stopped
                || state.song != self.song.name
                || state.tempo.value() != percent
            {
                state.stopped = stopped;
                state.tempo = protocol::transport::TempoPercent::new(percent)?;
                self.song.name.clone_into(&mut state.song);
                announcement.revision += 1;
            }
        }
        self.band.contact_players("leadership update", |p| {
            p.announce(announcement.revision, state)
        })
    }
}
