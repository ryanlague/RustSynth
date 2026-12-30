//! Synchronize the players, schedule a common deadline and confirm playback.
use super::{Change, Conductor, Handoff, Playback, Result};
use crate::config::{HANDOFF_TIMEOUT_US, SCHEDULE_LEAD_US};
use protocol::{Schedule, transport::TempoPercent};
use std::io;

impl Conductor {
    pub(super) fn sync_deadline(&mut self) -> Result<u64> {
        let epoch = self.epoch;
        self.band
            .contact_players("clock sync", |player| player.sync_clock(epoch))?;
        Ok(self.epoch.elapsed().as_micros() as u64 + SCHEDULE_LEAD_US)
    }

    pub(in crate::conductor) fn schedule_playback(
        &mut self,
        schedule: Schedule,
        change: Change,
    ) -> Result<()> {
        // A failed probe can remove a player whose parts were already prepared.
        // Repair the assignment before committing a deadline to any survivor.
        let earliest = loop {
            let deadline = self.sync_deadline()?;
            if !self.band.needs_assignment {
                break deadline;
            }
            self.band.reassign_tracks(&self.song)?;
        };
        // Preparation overlaps the button feedback. Slow players still get the full sync lead.
        let (clock, earliest) = match &change {
            Change::Song {
                outgoing,
                not_before_us,
            } => (outgoing.as_ref(), earliest.max(*not_before_us)),
            _ => (&self.song, earliest),
        };
        let (time, boundary) = self.playback.deadline(clock, earliest, schedule);
        let beat = if matches!(change, Change::Song { .. }) {
            0.0
        } else {
            boundary
        };
        let percent = match change {
            Change::Tempo(percent) => percent,
            _ => TempoPercent::new(self.song.tempo.percent())?,
        };
        let player_ids = self.band.schedule(time, Some((beat, percent)))?;

        let notice = self.advance_clock(&change, time, beat);
        let outgoing = match change {
            Change::Song { outgoing, .. } => Some(outgoing),
            _ => None,
        };
        self.scheduled_handoff = Some(Handoff {
            outgoing,
            notice,
            time_us: time,
            player_ids,
        });
        log::info!(
            "Handoff scheduled ({schedule}) at loop beat {boundary:.3} (zero-based), in {} ms.",
            time.saturating_sub(self.epoch.elapsed().as_micros() as u64) / 1000
        );
        Ok(())
    }

    fn advance_clock(&mut self, change: &Change, time: u64, beat: f64) -> Option<String> {
        // Only advance the clock after scheduling succeeded. Membership changes
        // keep the existing clock, including its loop count.
        match change {
            Change::Membership => None,
            Change::Resume => {
                self.playback =
                    Playback::running(time, self.playback.position_at(time, &self.song));
                Some(format!("Playback started at beat {beat:.3}."))
            }
            Change::Song { .. } => {
                self.playback = Playback::running(time, 0);
                Some(format!("Song changed: {}.", self.song.name))
            }
            Change::Tempo(percent) => {
                self.song.tempo.set_percent(percent.value());
                self.playback = Playback::running(time, self.song.offset_us(beat));
                Some(format!(
                    "Tempo changed to {}% at beat {beat:.3}.",
                    percent.value()
                ))
            }
        }
    }

    pub(in crate::conductor) fn confirm_handoff(&mut self) -> Result<()> {
        let now = self.epoch.elapsed().as_micros() as u64;
        let Some(handoff) = self
            .scheduled_handoff
            .take_if(|handoff| now >= handoff.time_us)
        else {
            return Ok(());
        };
        let mut all_applied = true;
        self.band
            .contact_players("handoff confirmation", |player| {
                if handoff.player_ids.contains(&player.id) {
                    let applied = player.has_applied_assignment()?;
                    if !applied && now - handoff.time_us > HANDOFF_TIMEOUT_US {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "Audio callback missed handoff",
                        ));
                    }
                    all_applied &= applied;
                }
                Ok(())
            })?;
        if all_applied {
            if matches!(self.playback, Playback::Stopped) {
                self.announcement.invalidate();
            }
            self.band
                .confirm_membership(&handoff.player_ids, self.playback.is_running());
            if matches!(self.playback, Playback::Stopped)
                && let Some(original) = handoff.outgoing
            {
                self.install_song(*original)?;
            }
            if let Some(notice) = handoff.notice {
                log::info!("{notice}");
            }
        } else {
            self.scheduled_handoff = Some(handoff);
        }
        Ok(())
    }
}
