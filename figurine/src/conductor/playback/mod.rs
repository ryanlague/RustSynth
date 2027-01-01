//! Handle transport actions and track the position within the current song.
mod handoff;

use super::{Conductor, Result, session_song::SessionSong};
use protocol::{
    Schedule,
    transport::{Action, TempoPercent},
};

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
pub(super) enum Change {
    Resume,
    Membership,
    Song {
        outgoing: Box<SessionSong>,
        not_before_us: u64,
    },
    Tempo(TempoPercent),
}

pub(super) struct Handoff {
    pub(super) outgoing: Option<Box<SessionSong>>,
    notice: Option<String>,
    time_us: u64,
    pub(super) player_ids: Vec<u8>,
}

impl Conductor {
    pub(super) fn handle_action(&mut self, action: Action, schedule: Schedule) -> Result<()> {
        if self.transfer.is_some() {
            return Err("Leadership change in progress".into());
        }
        match (action, self.playback.is_running()) {
            (Action::TransferLeadership(id), _) => self.transfer_leadership(id),
            (Action::NextSong | Action::PreviousSong, _) => {
                let name = engine::storage::songs::adjacent(
                    self.available_songs()?,
                    &self.song.name,
                    action == Action::NextSong,
                )?;
                let lead = if schedule == Schedule::Immediate {
                    crate::config::SKIP_SWEEP
                } else {
                    std::time::Duration::ZERO
                };
                self.queue_song(&name, schedule, lead)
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

    /// A pending loop-boundary change must not prolong playback during a leadership change.
    pub(super) fn stop_for_transfer(&mut self) -> Result<bool> {
        let Some(pending) = self.scheduled_handoff.as_ref() else {
            if self.playback.is_running() {
                self.schedule_hold(Action::Stop, Schedule::Immediate)?;
            } else {
                self.playback = Playback::Stopped;
            }
            return Ok(true);
        };
        // Once a deadline has passed, finish polling the in-flight replies.
        if self.epoch.elapsed().as_micros() >= u128::from(pending.time_us) {
            return Ok(false);
        }
        if matches!(self.playback, Playback::Stopped)
            && u128::from(pending.time_us)
                <= self.epoch.elapsed().as_micros() + u128::from(crate::config::SCHEDULE_LEAD_US)
        {
            return Ok(true);
        }
        self.song
            .tempo
            .set_percent(self.announcement.state.tempo.value());
        let outgoing = self.scheduled_handoff.take().and_then(|h| h.outgoing);
        self.schedule_hold(Action::Stop, Schedule::Immediate)?;
        if let Some(stop) = &mut self.scheduled_handoff {
            stop.outgoing = outgoing;
        }
        Ok(true)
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
            outgoing: None,
            notice: Some(notice),
            time_us: time,
            player_ids,
        });
        Ok(())
    }

    fn set_tempo(&mut self, percent: TempoPercent, schedule: Schedule) -> Result<()> {
        self.song.check_tempo(percent.value())?;
        if let Some(next) = &self.next_song {
            next.song.check_tempo(percent.value())?;
        }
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
