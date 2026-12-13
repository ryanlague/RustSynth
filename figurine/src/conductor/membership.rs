//! Apply one membership change at a time while the song is playing.
use super::{Conductor, Membership, Result, Schedule};

impl Conductor {
    pub(super) fn update_assignments(&mut self) -> Result<()> {
        if self.scheduled_handoff.is_some() {
            return Ok(());
        }
        if !self.needs_assignment
            && self
                .players
                .iter()
                .all(|p| p.membership == Membership::Playing && !p.leave_requested)
        {
            return Ok(());
        }
        self.finish_departures();
        if !self.playback.is_running() {
            for player in &mut self.players {
                if player.membership == Membership::Waiting {
                    player.membership = Membership::Playing;
                    self.needs_assignment = true;
                }
            }
            return self.prepare_until_ready();
        }

        // Recover lost parts first. Process one planned change per handoff so
        // overlapping requests keep their own musical boundaries.
        let Some(schedule) = self.next_change() else {
            return Ok(());
        };
        self.needs_assignment = true;
        self.prepare_until_ready()?;
        self.schedule_playback(schedule, None)?;
        Ok(())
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

    pub(super) fn finish_departures(&mut self) {
        let running = self.playback.is_running();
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
}
