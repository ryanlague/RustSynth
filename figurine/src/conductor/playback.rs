use super::{Conductor, HandoffPolicy, Result, session_song::SessionSong};
use protocol::transport::Action;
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
        last_reported_cycle: u64,
    },
}

impl Playback {
    pub(super) fn start_us(self) -> Option<u64> {
        match self {
            Self::Held { .. } => None,
            Self::Running { start_us, .. } => Some(start_us),
        }
    }
}

pub(super) struct Handoff {
    song_name: Option<String>,
    transport_notice: Option<String>,
    time_us: u64,
    pub(super) player_ids: Vec<u8>,
}

impl Conductor {
    pub(super) fn handle_action(&mut self, action: Action) -> Result<()> {
        if !matches!(action, Action::NextSong | Action::PreviousSong)
            && (self.scheduled_handoff.is_some() || self.next_song.is_some())
        {
            return Err("A playback handoff is pending. Try again after it completes.".into());
        }
        match (action, self.playback) {
            (Action::NextSong | Action::PreviousSong, _) => {
                let name = crate::fetch::file_system::adjacent_song(
                    &self.song.name,
                    action == Action::NextSong,
                )?;
                self.queue_song(&name)
            }
            (Action::Play, Playback::Running { .. }) => Err("Playback is already running".into()),
            (Action::Pause, Playback::Held { .. }) => {
                Err("Playback is already paused or stopped".into())
            }
            (Action::Stop, Playback::Held { .. }) => {
                self.playback = Playback::Held { offset_us: 0 };
                log::info!("Playback stopped at beat 0.");
                Ok(())
            }
            (Action::Play | Action::Toggle, Playback::Held { offset_us }) => {
                self.needs_assignment = true;
                self.prepare_until_ready()?;
                let beat = self.beat_at_offset(offset_us);
                let start = self.schedule_playback(None, Some(beat))?;
                self.playback = Playback::Running {
                    start_us: start - offset_us,
                    last_reported_cycle: 0,
                };
                log::info!("Play scheduled at beat {beat:.3}.");
                Ok(())
            }
            (Action::Pause | Action::Toggle | Action::Stop, Playback::Running { start_us, .. }) => {
                let epoch = self.epoch;
                self.contact_players("clock sync", |player| player.sync_clock(epoch))?;
                let time = self.epoch.elapsed().as_micros() as u64 + SCHEDULE_LEAD_US;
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
                let notice = if matches!(action, Action::Pause | Action::Toggle) {
                    let offset_us = (time - start_us) % self.song.loop_length_us;
                    self.playback = Playback::Held { offset_us };
                    let beat = self.beat_at_offset(offset_us);
                    log::info!("Pause scheduled at beat {beat:.3}.");
                    format!("Playback paused at beat {beat:.3}.")
                } else {
                    self.playback = Playback::Held { offset_us: 0 };
                    log::info!("Stop scheduled.");
                    "Playback stopped at beat 0.".into()
                };
                self.scheduled_handoff = Some(Handoff {
                    song_name: None,
                    transport_notice: Some(notice),
                    time_us: time,
                    player_ids,
                });
                Ok(())
            }
        }
    }

    fn beat_at_offset(&self, offset_us: u64) -> f64 {
        offset_us as f64 / self.song.loop_length_us as f64
            * f64::from(self.song.score.settings.beats)
    }

    pub(super) fn schedule_playback(
        &mut self,
        song_change: Option<(String, &SessionSong)>,
        start_beat: Option<f64>,
    ) -> Result<u64> {
        let epoch = self.epoch;
        self.contact_players("clock sync", |player| player.sync_clock(epoch))?;
        let earliest = (self.epoch.elapsed().as_micros() as u64) + SCHEDULE_LEAD_US;
        let (handoff_policy, timing_song, song_name) = match song_change {
            Some((name, outgoing)) => (HandoffPolicy::LoopBoundary, outgoing, Some(name)),
            None => (self.handoff_policy, &self.song, None),
        };
        let (time, beat) = match self.playback.start_us() {
            Some(start) => handoff_policy.handoff(
                &timing_song.score,
                start,
                earliest,
                timing_song.loop_length_us,
            ),
            None => (earliest, start_beat.unwrap_or_default()),
        };
        log::info!(
            "Handoff scheduled ({}) at loop beat {beat:.3} (zero-based), in {} ms.",
            handoff_policy.label(),
            time.saturating_sub(self.epoch.elapsed().as_micros() as u64) / 1000
        );
        self.contact_players("scheduling", |player| player.schedule(time, Some(beat)))?;
        self.scheduled_handoff = Some(Handoff {
            song_name,
            transport_notice: start_beat.map(|beat| format!("Playback started at beat {beat:.3}.")),
            time_us: time,
            player_ids: self.players.iter().map(|player| player.id).collect(),
        });
        Ok(time)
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
            last_reported_cycle,
        } = &mut self.playback
        else {
            return;
        };
        let now = self.epoch.elapsed().as_micros() as u64;
        let cycle = now.saturating_sub(*start_us) / self.song.loop_length_us;
        if cycle > *last_reported_cycle {
            *last_reported_cycle = cycle;
            log::debug!("Loop restarted at beat 0 (pass {}).", cycle + 1);
        }
    }
}
