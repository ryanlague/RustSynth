//! Musical leadership belongs to a player. The listener stays on the same host.
use super::{Conductor, Result, SessionSong, band::Membership};
use engine::character::Character;

/// Load the incoming song before interrupting playback. Install only after silence is confirmed.
pub(super) struct Transfer {
    id: u8,
    owner: Character,
    song: SessionSong,
}

/// Publish only confirmed song and tempo changes. Leadership can move mid-handoff.
pub(super) struct Announcement {
    revision: u64,
    pub state: protocol::BandState,
}

impl Announcement {
    pub fn new(
        song: &str,
        tempo: protocol::transport::TempoPercent,
        owner: Option<Character>,
    ) -> Self {
        Self {
            revision: 1,
            state: protocol::BandState {
                owner: owner.map_or(0, Character::wire_id),
                leader: protocol::LOCAL_PLAYER_ID,
                song: song.to_owned(),
                tempo,
                stopped: true,
            },
        }
    }
    fn confirm_playback(&mut self, song: &SessionSong, playback: super::Playback) -> Result<()> {
        let stopped = matches!(playback, super::Playback::Stopped);
        let percent = song.tempo.percent();
        if self.state.stopped != stopped
            || self.state.song != song.name
            || self.state.tempo.value() != percent
        {
            self.state.stopped = stopped;
            self.state.tempo = protocol::transport::TempoPercent::new(percent)?;
            song.name.clone_into(&mut self.state.song);
            self.invalidate();
        }
        Ok(())
    }

    pub fn invalidate(&mut self) {
        self.revision += 1;
    }
}
impl Conductor {
    pub(super) fn owner(&self) -> Option<Character> {
        Character::from_wire(self.announcement.state.owner)
    }

    fn eligible(&self, id: u8) -> Option<Character> {
        self.band
            .players
            .iter()
            .find(|p| p.id == id && !p.leave_requested && p.membership != Membership::Leaving)
            .map(|p| p.name.character)
    }

    fn elect(&mut self, id: u8) {
        self.announcement.state.leader = id;
        self.announcement.invalidate();
        log::info!("Player {id} is now conductor.");
    }

    pub(super) fn transfer_leadership(&mut self, id: u8) -> Result<()> {
        let current = self.announcement.state.leader;
        if self.eligible(current).is_none() || self.transfer.is_some() {
            return Err("Leadership change in progress".into());
        }
        if current == id {
            return Ok(());
        }
        let character = self
            .eligible(id)
            .ok_or_else(|| format!("Player {id} is not connected"))?;
        if self.owner().is_some() {
            self.begin_transfer(id, character)?;
        } else {
            self.elect(id);
        }
        Ok(())
    }

    fn begin_transfer(&mut self, id: u8, owner: Character) -> Result<()> {
        let mut song = SessionSong::load(&owner.first_song()?, Some((id, owner)))?;
        song.check_tempo(self.announcement.state.tempo.value())?;
        song.tempo
            .set_percent(self.announcement.state.tempo.value());
        self.next_song = None;
        self.transfer = Some(Transfer { id, owner, song });
        Ok(())
    }

    fn finish_transfer(&mut self, transfer: Transfer) -> Result<()> {
        let previous = self.install_song(transfer.song)?;
        // Sending the song or preparing tracks can reveal a lost candidate.
        if self.eligible(transfer.id) != Some(transfer.owner) {
            log::warn!(
                "Player {} left during transfer. Restoring {}.",
                transfer.id,
                previous.name
            );
            self.install_song(previous)?;
            return Ok(());
        }
        self.announcement.state.owner = transfer.owner.wire_id();
        self.elect(transfer.id);
        log::info!("{} selected. Waiting for play.", self.song.name);
        Ok(())
    }

    pub(super) fn refresh_leadership(&mut self) -> Result<()> {
        // A candidate can disconnect while the old song is stopping.
        if self
            .transfer
            .as_ref()
            .is_some_and(|t| self.eligible(t.id) != Some(t.owner))
        {
            self.transfer = None;
        }
        if self.transfer.is_none() && self.eligible(self.announcement.state.leader).is_none() {
            let id = protocol::LOCAL_PLAYER_ID;
            if self.owner().is_some() {
                self.begin_transfer(id, self.eligible(id).ok_or("Local player disconnected")?)?;
            } else {
                self.next_song = None;
                if !self.stop_for_transfer()? {
                    return Ok(());
                }
                self.elect(id);
            }
        }
        // Wait for every stop confirmation before installing a new arrangement.
        if self.transfer.is_some()
            && self.stop_for_transfer()?
            && self.scheduled_handoff.is_none()
            && let Some(transfer) = self.transfer.take()
        {
            self.finish_transfer(transfer)?;
        }
        let announcement = &mut self.announcement;
        if self.scheduled_handoff.is_none() {
            announcement.confirm_playback(&self.song, self.playback)?;
        }
        self.band.contact_players("leadership update", |p| {
            p.announce(announcement.revision, &announcement.state)
        })
    }
}
