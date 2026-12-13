use super::{Conductor, Result, session_song::SessionSong};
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
            (Action::SetHandoffPolicy(policy), _) => {
                self.handoff_policy = policy;
                log::info!("Player join and leave schedule set to {policy}.");
                Ok(())
            }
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

        self.contact_players("tempo preparation", |player| player.prepare_tracks())?;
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

    struct NoListener;

    impl std::fmt::Display for NoListener {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("test")
        }
    }

    impl crate::network::Listener for NoListener {
        fn try_accept(&self) -> io::Result<Option<crate::network::Stream>> {
            Ok(None)
        }
    }

    fn playing() -> Conductor {
        let mut conductor = Conductor::new(Box::new(NoListener), "hey_jude").unwrap();
        conductor.playback = Playback::running(0, 0);
        conductor
    }

    #[test]
    fn pause_and_toggle_keep_the_scheduled_position_but_stop_rewinds() {
        for action in [Action::Pause, Action::Toggle, Action::Stop] {
            let mut conductor = playing();
            let clock = conductor.playback;
            conductor.handle_action(action, Schedule::NextBeat).unwrap();
            let deadline = conductor.scheduled_handoff.unwrap().time_us;
            let position = clock.position_at(deadline, &conductor.song);
            let Playback::Held { offset_us } = conductor.playback else {
                panic!("Expected playback to be held after {action:?}");
            };
            assert_eq!(offset_us, if action == Action::Stop { 0 } else { position });
        }
    }

    #[test]
    fn policy_change_leaves_pending_pause_and_queued_song_alone() {
        let mut c = playing();
        assert_eq!(c.handoff_policy, Schedule::NextNote);
        c.handle_action(Action::Pause, Schedule::LoopBoundary)
            .unwrap();
        let deadline = c.scheduled_handoff.as_ref().unwrap().time_us;
        assert_eq!(deadline % c.song.loop_length_us(), 0);
        assert!(matches!(c.playback, Playback::Held { offset_us: 0 }));
        c.handle_action(Action::NextSong, Schedule::NextNote)
            .unwrap();
        c.handle_action(
            Action::SetHandoffPolicy(Schedule::NextBeat),
            Schedule::Immediate,
        )
        .unwrap();
        assert_eq!(c.handoff_policy, Schedule::NextBeat);
        assert_eq!(c.scheduled_handoff.as_ref().unwrap().time_us, deadline);
        assert_eq!(c.next_song.unwrap().1, Schedule::NextNote);
    }

    #[test]
    fn tempo_change_uses_the_old_clock_then_resumes_at_the_same_beat() {
        let mut c = playing();
        let old = SessionSong::load("hey_jude").unwrap();
        c.handle_action(
            Action::Tempo(TempoPercent::new(75).unwrap()),
            Schedule::NextBeat,
        )
        .unwrap();
        let deadline = c.scheduled_handoff.unwrap().time_us;
        let beat = old.beat_at(deadline % old.loop_length_us()).round();
        assert_eq!(old.offset_us(beat), deadline % old.loop_length_us());
        assert_eq!(c.song.tempo.percent(), 75);
        assert_eq!(
            c.playback.position_at(deadline, &c.song),
            c.song.offset_us(beat)
        );
    }

    #[cfg(unix)]
    #[test]
    fn song_switch_uses_outgoing_beat_and_sends_zero_to_player() {
        use protocol::Command;
        use rust_synth_engine::config::MAX_PROJECT_FILE_BYTES;
        use std::os::unix::net::UnixStream;
        let mut c = playing();
        let (mut client, server) = UnixStream::pair().unwrap();
        let player = std::thread::spawn(move || {
            protocol::handshake(&mut client, 2).unwrap();
            protocol::receive_song(&mut client, MAX_PROJECT_FILE_BYTES).unwrap();
            loop {
                match Command::read(&mut client).unwrap() {
                    Command::ReplaceSong => {
                        protocol::receive_song(&mut client, MAX_PROJECT_FILE_BYTES).unwrap();
                        protocol::send_ready(&mut client).unwrap();
                    }
                    Command::AssignTracks(_) => protocol::send_ready(&mut client).unwrap(),
                    Command::ReadClock => protocol::send_time(&mut client, 1_000_000).unwrap(),
                    Command::Schedule { beat, .. } => return beat,
                    _ => panic!("Unexpected player command"),
                }
            }
        });
        c.accept_connection(Box::new(server)).unwrap();
        let old = SessionSong::load("hey_jude").unwrap();
        c.queue_song("dammit", Schedule::NextBeat).unwrap();
        c.apply_song_change().unwrap();
        assert_eq!(player.join().unwrap(), 0.0);
        let deadline = c.scheduled_handoff.unwrap().time_us;
        let position = deadline % old.loop_length_us();
        assert_eq!(old.offset_us(old.beat_at(position).round()), position);
        assert_eq!(c.playback.position_at(deadline, &c.song), 0);
    }

    #[test]
    fn slower_clock_preserves_position_and_schedules_the_next_prelude_note() {
        let mut song = SessionSong::load("bwv_847").unwrap();
        assert_eq!(song.offset_us(108.0), 54_000_000);
        assert_eq!(song.offset_us(132.0), 63_000_000);
        assert_eq!(song.offset_us(134.0), 66_000_000);
        assert_eq!(song.offset_us(136.0), 69_000_000);
        let beat = song.beat_at(54_000_000);
        song.tempo.set_percent(50);
        let clock = Playback::running(1_000_000, song.offset_us(beat));
        let position = clock.position_at(1_000_001, &song);
        assert_eq!(
            clock.deadline(&song, 1_000_001, Schedule::Immediate),
            (1_000_001, song.beat_at(position))
        );
        assert_eq!(
            clock.deadline(&song, 1_000_000, Schedule::NextBeat),
            (1_000_000, 108.0)
        );
        assert_eq!(
            clock.deadline(&song, 1_000_001, Schedule::NextBeat),
            (1_750_000, 109.0)
        );
        assert_eq!(
            clock.deadline(&song, 53_499_999, Schedule::NextBeat),
            (53_500_000, 0.0)
        );
        assert_eq!(
            song.handoff(Schedule::NextNote, 1_000_001, position),
            (1_187_500, 108.25)
        );
        assert_eq!(
            song.handoff(Schedule::LoopBoundary, 1_000_001, position),
            (53_500_000, 0.0)
        );
        assert_eq!(clock.position_at(53_500_000, &song), 0);
    }
}
