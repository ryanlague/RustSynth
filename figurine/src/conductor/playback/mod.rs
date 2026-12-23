use super::{Conductor, Result, session_song::SessionSong};
use protocol::{
    Schedule,
    transport::{Action, TempoPercent},
};
use std::io;

use crate::config::{HANDOFF_TIMEOUT_US, SCHEDULE_LEAD_US};

#[derive(Clone, Copy)]
pub(super) enum Playback {
    Stopped,
    Paused {
        offset_us: u64,
    },
    Running {
        start_us: u64,
        offset_us: u64,
        last_reported_cycle: u64,
    },
}

impl Playback {
    // A slower tempo can move the implied loop origin before device startup.
    // Anchor the clock to an actual deadline and a position within the loop.
    fn position_at(self, time_us: u64, song: &SessionSong) -> u64 {
        match self {
            Self::Stopped => 0,
            Self::Paused { offset_us } => offset_us,
            Self::Running {
                start_us,
                offset_us,
                ..
            } => (time_us.saturating_sub(start_us) + offset_us) % song.loop_length_us(),
        }
    }

    fn deadline(self, song: &SessionSong, earliest: u64, schedule: Schedule) -> (u64, f64) {
        let position = self.position_at(earliest, song);
        if self.is_running() {
            song.handoff(schedule, earliest, position)
        } else {
            (earliest, song.beat_at(position))
        }
    }

    pub(super) fn running(start_us: u64, offset_us: u64) -> Self {
        Self::Running {
            start_us,
            offset_us,
            last_reported_cycle: 0,
        }
    }

    pub(super) fn is_running(self) -> bool {
        matches!(self, Self::Running { .. })
    }
}

/// Which clock determines the boundary and where the incoming part begins.
pub(super) enum Change<'a> {
    Resume,
    Membership,
    Song { outgoing: &'a SessionSong },
    Tempo(TempoPercent),
}

pub(super) struct Handoff {
    notice: Option<String>,
    time_us: u64,
    pub(super) player_ids: Vec<u8>,
}

impl Conductor {
    pub(super) fn handle_action(&mut self, action: Action, schedule: Schedule) -> Result<()> {
        match (action, self.playback.is_running()) {
            (Action::NextSong | Action::PreviousSong, _) => {
                let name =
                    engine::storage::songs::adjacent(&self.song.name, action == Action::NextSong)?;
                self.queue_song(&name, schedule)
            }
            _ if self.scheduled_handoff.is_some() || self.next_song.is_some() => {
                Err("A playback handoff is pending. Try again after it completes.".into())
            }
            (Action::Tempo(percent), _) => self.set_tempo(percent, schedule),
            (Action::Play, true) => Err("Playback is already running".into()),
            (Action::Pause, false) => Err("Playback is already paused or stopped".into()),
            (Action::Stop, false) => {
                self.playback = Playback::Stopped;
                log::info!("Playback stopped at beat 0.");
                Ok(())
            }
            (Action::Play | Action::Toggle, false) => self.resume(),
            (Action::Pause | Action::Toggle | Action::Stop, true) => {
                self.schedule_hold(action, schedule)
            }
        }
    }

    fn resume(&mut self) -> Result<()> {
        self.update_assignments()?;
        self.band.prepare_current_parts(&self.song)?;
        self.schedule_playback(Schedule::Immediate, Change::Resume)
    }

    fn schedule_hold(&mut self, action: Action, schedule: Schedule) -> Result<()> {
        let earliest = self.sync_deadline()?;
        let (time, beat) = self.playback.deadline(&self.song, earliest, schedule);
        let player_ids = self.band.schedule(time, None)?;
        let (playback, notice) = if action == Action::Stop {
            log::info!("Stop scheduled ({schedule}) at beat {beat:.3}.");
            (Playback::Stopped, "Playback stopped at beat 0.".into())
        } else {
            log::info!("Pause scheduled ({schedule}) at beat {beat:.3}.");
            (
                Playback::Paused {
                    offset_us: self.playback.position_at(time, &self.song),
                },
                format!("Playback paused at beat {beat:.3}."),
            )
        };
        self.playback = playback;
        self.scheduled_handoff = Some(Handoff {
            notice: Some(notice),
            time_us: time,
            player_ids,
        });
        Ok(())
    }

    fn set_tempo(&mut self, percent: TempoPercent, schedule: Schedule) -> Result<()> {
        if self.song.tempo.percent() == percent.value() {
            return Ok(());
        }
        let paused_beat = match self.playback {
            Playback::Running { .. } => {
                self.band.prepare_current_parts(&self.song)?;
                return self.schedule_playback(schedule, Change::Tempo(percent));
            }
            Playback::Paused { offset_us } => Some(self.song.beat_at(offset_us)),
            Playback::Stopped => None,
        };
        self.song.tempo.set_percent(percent.value());
        if let Some(beat) = paused_beat {
            self.playback = Playback::Paused {
                offset_us: self.song.offset_us(beat),
            };
        }
        log::info!("Tempo set to {}%.", percent.value());
        Ok(())
    }

    fn sync_deadline(&mut self) -> Result<u64> {
        let epoch = self.epoch;
        self.band
            .contact_players("clock sync", |player| player.sync_clock(epoch))?;
        Ok(self.epoch.elapsed().as_micros() as u64 + SCHEDULE_LEAD_US)
    }

    pub(super) fn schedule_playback(
        &mut self,
        schedule: Schedule,
        change: Change<'_>,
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
        let clock = match change {
            Change::Song { outgoing } => outgoing,
            _ => &self.song,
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

        // Only advance the clock after scheduling succeeded. Membership changes
        // keep the existing clock, including its loop count.
        let notice = match change {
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
        };
        self.scheduled_handoff = Some(Handoff {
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

    pub(super) fn confirm_handoff(&mut self) -> Result<()> {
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
            self.band
                .confirm_membership(&handoff.player_ids, self.playback.is_running());
            if let Some(notice) = handoff.notice {
                log::info!("{notice}");
            }
        } else {
            self.scheduled_handoff = Some(handoff);
        }
        Ok(())
    }

    pub(super) fn report_loop_restart(&mut self) {
        let Playback::Running {
            start_us,
            offset_us,
            last_reported_cycle,
        } = &mut self.playback
        else {
            return;
        };
        let now = self.epoch.elapsed().as_micros() as u64;
        let cycle = (now.saturating_sub(*start_us) + *offset_us) / self.song.loop_length_us();
        if cycle > *last_reported_cycle {
            *last_reported_cycle = cycle;
            log::debug!("Loop restarted at beat 0 (pass {}).", cycle + 1);
        }
    }
}

#[cfg(test)]
mod tests;
