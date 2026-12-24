//! Manage membership and track which players have joined playback.
mod assignments;
mod connected_player;
mod connections;

use super::{Conductor, Result, Schedule, SessionSong};
use connected_player::ConnectedPlayer;
pub(super) use connected_player::Membership;
use engine::character::CharacterName;
use protocol::transport::TempoPercent;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Band {
    pub(super) players: Vec<ConnectedPlayer>,
    /// IDs remain active until the audio handoff is confirmed.
    pub(super) active_ids: Vec<u8>,
    names: BTreeMap<u8, CharacterName>,
    pub(super) needs_assignment: bool,
}

impl Conductor {
    pub(super) fn update_assignments(&mut self) -> Result<()> {
        if self.scheduled_handoff.is_none()
            && let Some(schedule) = self.band.update(&self.song, self.playback.is_running())?
        {
            self.schedule_playback(schedule, super::playback::Change::Membership)?;
        }
        Ok(())
    }
}

impl Band {
    fn update(&mut self, song: &SessionSong, running: bool) -> Result<Option<Schedule>> {
        if !self.needs_assignment
            && self
                .players
                .iter()
                .all(|p| p.membership == Membership::Playing && !p.leave_requested)
        {
            return Ok(None);
        }
        self.finish_departures(running);
        if !running {
            for player in &mut self.players {
                if player.membership == Membership::Waiting {
                    player.membership = Membership::Playing;
                    self.needs_assignment = true;
                }
            }
            if self.needs_assignment {
                self.reassign_tracks(song)?;
            }
            return Ok(None);
        }

        // Recover lost parts first. Process one planned change per handoff so
        // overlapping requests keep their own musical boundaries.
        let Some(schedule) = self.next_change() else {
            return Ok(None);
        };
        self.reassign_tracks(song)?;
        Ok(Some(schedule))
    }

    fn next_change(&mut self) -> Option<Schedule> {
        if self.needs_assignment {
            return Some(Schedule::DEFAULT_MEMBERSHIP);
        }
        if let Some(player) = self.players.iter_mut().find(|p| p.leave_requested) {
            player.membership = Membership::Leaving;
            return Some(player.schedule_preference);
        }
        let player = self
            .players
            .iter_mut()
            .find(|p| p.membership == Membership::Waiting)?;
        player.membership = Membership::Playing;
        Some(player.schedule_preference)
    }

    pub(super) fn finish_departures(&mut self, running: bool) {
        self.players.retain_mut(|player| {
            match player.membership {
                Membership::Leaving => {}
                Membership::Waiting if player.leave_requested => {}
                Membership::Playing if player.leave_requested && !running => {
                    self.needs_assignment = true;
                }
                _ => return true,
            }
            if let Err(error) = player.end_session() {
                log::warn!("Could not notify {} of departure: {error}", player.name);
            }
            if !running || player.membership == Membership::Waiting {
                log::info!("{} left the session.", player.name);
            }
            false
        });
        // No audio callback will confirm departures while playback is held.
        if !running {
            self.active_ids
                .retain(|id| self.players.iter().any(|p| p.id == *id));
        }
    }

    /// Return only the players that successfully received a command and owe a confirmation.
    pub(super) fn schedule(
        &mut self,
        time: u64,
        position: Option<(f64, TempoPercent)>,
    ) -> Result<Vec<u8>> {
        let mut participants = Vec::with_capacity(self.players.len());
        self.contact_players("scheduling", |player| {
            let command = match player.membership {
                Membership::Waiting => return Ok(()),
                Membership::Playing => position,
                Membership::Leaving => None,
            };
            player.schedule(time, command)?;
            participants.push(player.id);
            Ok(())
        })?;
        Ok(participants)
    }

    pub(super) fn confirm_membership(&mut self, participants: &[u8], running: bool) {
        self.finish_departures(running);
        let present: Vec<_> = self
            .players
            .iter()
            .map(|p| p.id)
            .filter(|id| participants.contains(id))
            .collect();
        for id in present.iter().filter(|id| !self.active_ids.contains(id)) {
            log::info!("{} joined playback.", self.names[id]);
        }
        for id in self.active_ids.iter().filter(|id| !present.contains(id)) {
            log::info!("{} left playback; parts reassigned.", self.names[id]);
        }
        self.active_ids = present;
    }
}
