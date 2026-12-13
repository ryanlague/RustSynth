use super::{Conductor, Membership, Result, session_song::SessionSong};
use protocol::{
    Schedule,
    transport::{Action, TempoPercent},
};
use std::io;

const HANDOFF_TIMEOUT_US: u64 = 5_000_000;
const SCHEDULE_LEAD_US: u64 = 500_000;

#[derive(Clone, Copy)]
pub(super) enum Playback {
    Held {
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
            Self::Held { offset_us } => offset_us,
            Self::Running {
                start_us,
                offset_us,
                ..
            } => (time_us.saturating_sub(start_us) + offset_us) % song.loop_length_us(),
        }
    }

    fn deadline(self, song: &SessionSong, earliest: u64, schedule: Schedule) -> (u64, f64) {
        match self {
            Self::Held { offset_us } => (earliest, song.beat_at(offset_us)),
            Self::Running { .. } => {
                song.handoff(schedule, earliest, self.position_at(earliest, song))
            }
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

pub(super) struct Handoff {
    song_name: Option<String>,
    transport_notice: Option<String>,
    time_us: u64,
    pub(super) player_ids: Vec<u8>,
}

impl Conductor {
    pub(super) fn handle_action(&mut self, action: Action, schedule: Schedule) -> Result<()> {
        match (action, self.playback) {
            (Action::NextSong | Action::PreviousSong, _) => {
                let name = rust_synth_engine::storage::songs::adjacent(
                    &self.song.name,
                    action == Action::NextSong,
                )?;
                self.queue_song(&name, schedule)
            }
            _ if self.scheduled_handoff.is_some() || self.next_song.is_some() => {
                Err("A playback handoff is pending. Try again after it completes.".into())
            }
            (Action::Tempo(percent), _) => self.set_tempo(percent, schedule),
            (Action::Play, Playback::Running { .. }) => Err("Playback is already running".into()),
            (Action::Pause, Playback::Held { .. }) => {
                Err("Playback is already paused or stopped".into())
            }
            (Action::Stop, Playback::Held { .. }) => {
                self.playback = Playback::Held { offset_us: 0 };
                log::info!("Playback stopped at beat 0.");
                Ok(())
            }
            (Action::Play | Action::Toggle, Playback::Held { offset_us }) => self.resume(offset_us),
            (Action::Pause | Action::Toggle | Action::Stop, Playback::Running { .. }) => {
                self.schedule_hold(action, schedule)
            }
        }
    }

    fn resume(&mut self, offset_us: u64) -> Result<()> {
        self.needs_assignment = true;
        self.prepare_until_ready()?;
        let start = self.schedule_playback(Schedule::Immediate, None)?;
        self.playback = Playback::running(start, offset_us);
        log::info!(
            "Play scheduled at beat {:.3}.",
            self.song.beat_at(offset_us)
        );
        Ok(())
    }

    fn schedule_hold(&mut self, action: Action, schedule: Schedule) -> Result<()> {
        let earliest = self.sync_deadline()?;
        let (time, beat) = self.playback.deadline(&self.song, earliest, schedule);
        let player_ids: Vec<_> = self
            .players
            .iter()
            .filter(|player| self.active_ids.contains(&player.id))
            .map(|player| player.id)
            .collect();
        self.contact_players("transport", |player| {
            if player_ids.contains(&player.id) {
                player.schedule(time, None)?;
            }
            Ok(())
        })?;
        let (offset_us, notice) = if action == Action::Stop {
            log::info!("Stop scheduled ({schedule}) at beat {beat:.3}.");
            (0, "Playback stopped at beat 0.".into())
        } else {
            log::info!("Pause scheduled ({schedule}) at beat {beat:.3}.");
            (
                self.playback.position_at(time, &self.song),
                format!("Playback paused at beat {beat:.3}."),
            )
        };
        self.playback = Playback::Held { offset_us };
        self.scheduled_handoff = Some(Handoff {
            song_name: None,
            transport_notice: Some(notice),
            time_us: time,
            player_ids,
        });
        Ok(())
    }

    fn set_tempo(&mut self, percent: TempoPercent, schedule: Schedule) -> Result<()> {
        if self.song.tempo.percent() == percent.value() {
            return Ok(());
        }
        if let Playback::Held { offset_us } = self.playback {
            let beat = self.song.beat_at(offset_us);
            self.song.tempo.set_percent(percent.value());
            self.playback = Playback::Held {
                offset_us: self.song.offset_us(beat),
            };
            log::info!("Tempo set to {}%.", percent.value());
            return Ok(());
        }

        self.contact_players("tempo preparation", |player| {
            if player.membership == Membership::Playing {
                player.prepare_tracks()?;
            }
            Ok(())
        })?;
        let earliest = self.sync_deadline()?;
        let (time, beat) = self.playback.deadline(&self.song, earliest, schedule);
        self.schedule_part(
            time,
            beat,
            percent,
            None,
            Some(format!(
                "Tempo changed to {}% at beat {beat:.3}.",
                percent.value()
            )),
        )?;
        self.song.tempo.set_percent(percent.value());
        self.playback = Playback::running(time, self.song.offset_us(beat));
        log::info!(
            "Tempo change to {}% scheduled ({schedule}) at beat {beat:.3}.",
            percent.value()
        );
        Ok(())
    }

    fn sync_deadline(&mut self) -> Result<u64> {
        let epoch = self.epoch;
        self.contact_players("clock sync", |player| player.sync_clock(epoch))?;
        Ok(self.epoch.elapsed().as_micros() as u64 + SCHEDULE_LEAD_US)
    }

    pub(super) fn schedule_playback(
        &mut self,
        schedule: Schedule,
        outgoing: Option<&SessionSong>,
    ) -> Result<u64> {
        let earliest = self.sync_deadline()?;
        let (time, boundary) =
            self.playback
                .deadline(outgoing.unwrap_or(&self.song), earliest, schedule);
        // The old song sets the deadline. The new song always starts at zero.
        let beat = if outgoing.is_some() { 0.0 } else { boundary };
        let song_name = outgoing.map(|_| self.song.name.clone());
        log::info!(
            "Handoff scheduled ({schedule}) at loop beat {boundary:.3} (zero-based), in {} ms.",
            time.saturating_sub(self.epoch.elapsed().as_micros() as u64) / 1000
        );
        let notice =
            (!self.playback.is_running()).then(|| format!("Playback started at beat {beat:.3}."));
        self.schedule_part(
            time,
            beat,
            TempoPercent::new(self.song.tempo.percent())?,
            song_name,
            notice,
        )?;
        Ok(time)
    }

    fn schedule_part(
        &mut self,
        time: u64,
        beat: f64,
        percent: TempoPercent,
        song_name: Option<String>,
        transport_notice: Option<String>,
    ) -> Result<()> {
        self.contact_players("scheduling", |player| match player.membership {
            Membership::Waiting => Ok(()),
            Membership::Playing => player.schedule(time, Some((beat, percent))),
            Membership::Leaving => player.schedule(time, None),
        })?;
        self.scheduled_handoff = Some(Handoff {
            song_name,
            transport_notice,
            time_us: time,
            player_ids: self
                .players
                .iter()
                .filter(|p| p.membership != Membership::Waiting)
                .map(|player| player.id)
                .collect(),
        });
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
        self.contact_players("handoff confirmation", |player| {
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
            self.finish_departures();
            let present = self
                .players
                .iter()
                .map(|player| player.id)
                .filter(|id| handoff.player_ids.contains(id))
                .collect();
            self.report_membership(present);
            if let Some(notice) = handoff.transport_notice {
                log::info!("{notice}");
            }
            if let Some(name) = handoff.song_name {
                log::info!("Song changed: {name}.");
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
