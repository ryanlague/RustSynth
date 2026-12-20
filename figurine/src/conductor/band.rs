//! Membership, assignments and confirmed playback identities.
mod connections;
use super::{
    Conductor, Membership, Result, Schedule, SessionSong, connected_player::ConnectedPlayer,
};
use protocol::transport::TempoPercent;
use rust_synth_engine::{
    assignment::{self, Assignment},
    character::CharacterName,
};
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

    pub(super) fn prepare_current_parts(&mut self, song: &SessionSong) -> Result<()> {
        if !self.needs_assignment {
            self.contact_players("playback preparation", |player| {
                if player.membership == Membership::Playing {
                    player.prepare_tracks()?;
                }
                Ok(())
            })?;
        }
        if self.needs_assignment {
            self.reassign_tracks(song)?;
        }
        Ok(())
    }

    pub(super) fn reassign_tracks(&mut self, song: &SessionSong) -> Result<()> {
        // Sending a part can reveal a lost player. Retry with the survivors.
        loop {
            self.needs_assignment = false;
            self.prepare_assignments(song)?;
            if !self.needs_assignment {
                return Ok(());
            }
        }
    }

    fn prepare_assignments(&mut self, song: &SessionSong) -> Result<()> {
        let requests: Vec<_> = self
            .players
            .iter()
            .filter(|player| player.membership == Membership::Playing)
            .map(|player| (player.id, player.name.character.preferred_family()))
            .collect();
        let parts = Assignment::distribute(&song.tracks, &requests)?;
        log::info!("Preparing track assignments.");
        log::info!(
            "\n{}",
            assignment::format_table(&song.score, &parts, |id| self.names[&id])
        );
        self.send_assignments(parts)
    }

    fn send_assignments(&mut self, mut parts: Vec<Assignment>) -> Result<()> {
        // Validate the complete lineup before sending anything. Each ID must occur once.
        let mut playing = self
            .players
            .iter()
            .filter(|p| p.membership == Membership::Playing);
        if parts.len() != playing.clone().count()
            || !playing.all(|player| parts.iter().any(|part| part.player_id == player.id))
        {
            return Err("Assignments do not match the current players".into());
        }
        self.contact_players("assignment", |player| {
            if let Some(index) = parts.iter().position(|part| part.player_id == player.id) {
                player.assign_tracks(parts.swap_remove(index).track_ids)?;
            }
            Ok(())
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    #[test]
    fn assignments_follow_ids_even_when_delivered_in_reverse_order() {
        let mut band = Band::default();
        let mut workers = Vec::new();
        for id in [1, 2] {
            let (mut client, server) = UnixStream::pair().unwrap();
            workers.push(std::thread::spawn(move || {
                let (assigned, _) =
                    protocol::handshake(&mut client, 2, Schedule::NextNote).unwrap();
                assert_eq!(assigned, id);
                protocol::receive_song(&mut client, 16).unwrap();
                let protocol::Command::AssignTracks(tracks) =
                    protocol::Command::read(&mut client).unwrap()
                else {
                    panic!("expected assignment")
                };
                protocol::send_ready(&mut client).unwrap();
                (id, tracks)
            }));
            let mut server: crate::network::ConductorStream = Box::new(server);
            let protocol::Request::Join(character, schedule) =
                protocol::Request::read(&mut server).unwrap()
            else {
                panic!("expected join")
            };
            band.welcome(server, character, schedule, &[], b"{}")
                .unwrap();
            band.players.last_mut().unwrap().membership = Membership::Playing;
        }

        let part = |player_id| Assignment {
            player_id,
            track_ids: vec![10 * player_id],
        };
        assert!(band.send_assignments(vec![part(1), part(1)]).is_err());
        band.send_assignments(vec![part(2), part(1)]).unwrap();
        for worker in workers {
            let (id, tracks) = worker.join().unwrap();
            assert_eq!(tracks, [10 * id]);
        }
    }
}
