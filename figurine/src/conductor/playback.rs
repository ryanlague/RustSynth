use super::{Conductor, HandoffPolicy, Result, session_song::SessionSong};
use protocol::transport::{Action, TempoPercent};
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
            (Action::Tempo(percent), _) => self.set_tempo(percent),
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
                let beat = self.song.beat_at(offset_us);
                let start = self.schedule_playback(None, Some(beat))?;
                self.playback = Playback::Running {
                    start_us: start,
                    offset_us,
                    last_reported_cycle: 0,
                };
                log::info!("Play scheduled at beat {beat:.3}.");
                Ok(())
            }
            (Action::Pause | Action::Toggle | Action::Stop, Playback::Running { .. }) => {
                let time = self.sync_deadline()?;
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
                    let offset_us = self.playback.position_at(time, &self.song);
                    self.playback = Playback::Held { offset_us };
                    let beat = self.song.beat_at(offset_us);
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

    fn set_tempo(&mut self, percent: TempoPercent) -> Result<()> {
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

        self.contact_players("tempo preparation", |player| player.prepare_tracks())?;
        let time = self.sync_deadline()?;
        let beat = self
            .song
            .beat_at(self.playback.position_at(time, &self.song));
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
        self.playback = Playback::Running {
            start_us: time,
            offset_us: self.song.offset_us(beat),
            last_reported_cycle: 0,
        };
        log::info!(
            "Tempo change to {}% scheduled at beat {beat:.3}.",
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
        song_change: Option<(String, &SessionSong)>,
        start_beat: Option<f64>,
    ) -> Result<u64> {
        let earliest = self.sync_deadline()?;
        let (handoff_policy, timing_song, song_name) = match song_change {
            Some((name, outgoing)) => (HandoffPolicy::LoopBoundary, outgoing, Some(name)),
            None => (self.handoff_policy, &self.song, None),
        };
        let (time, beat) = match self.playback.start_us() {
            Some(_) => handoff_policy.handoff(
                timing_song,
                earliest,
                self.playback.position_at(earliest, timing_song),
            ),
            None => (earliest, start_beat.unwrap_or_default()),
        };
        log::info!(
            "Handoff scheduled ({}) at loop beat {beat:.3} (zero-based), in {} ms.",
            handoff_policy.label(),
            time.saturating_sub(self.epoch.elapsed().as_micros() as u64) / 1000
        );
        let notice = start_beat.map(|beat| format!("Playback started at beat {beat:.3}."));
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
        self.contact_players("scheduling", |player| {
            player.schedule(time, Some((beat, percent)))
        })?;
        self.scheduled_handoff = Some(Handoff {
            song_name,
            transport_notice,
            time_us: time,
            player_ids: self.players.iter().map(|player| player.id).collect(),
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
mod tests {
    use super::*;
    use rust_synth_engine::song::Song;

    #[test]
    fn slower_clock_preserves_position_and_schedules_the_next_prelude_note() {
        let score = Song::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../data/projects/bwv_847.rustsynth.json"
        ))
        .unwrap();
        let mut song = SessionSong {
            tempo: rust_synth_engine::tempo::TempoMap::new(&score.tempo_changes),
            score,
            bytes: vec![],
            tracks: vec![],
            name: "bwv_847".into(),
        };
        assert_eq!(song.offset_us(108.0), 54_000_000);
        assert_eq!(song.offset_us(132.0), 63_000_000);
        assert_eq!(song.offset_us(134.0), 66_000_000);
        assert_eq!(song.offset_us(136.0), 69_000_000);
        let beat = song.beat_at(54_000_000);
        song.tempo.set_percent(50);
        let clock = Playback::Running {
            start_us: 1_000_000,
            offset_us: song.offset_us(beat),
            last_reported_cycle: 0,
        };
        let position = clock.position_at(1_000_001, &song);
        assert_eq!(
            HandoffPolicy::NextNote.handoff(&song, 1_000_001, position),
            (1_187_500, 108.25)
        );
        assert_eq!(
            HandoffPolicy::LoopBoundary.handoff(&song, 1_000_001, position),
            (53_500_000, 0.0)
        );
        assert_eq!(clock.position_at(53_500_000, &song), 0);
    }
}
