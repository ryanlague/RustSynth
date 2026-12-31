//! Exercise transport commands and handoffs on the conductor clock.
use super::*;
#[cfg(unix)]
use crate::conductor::band::Membership;
use std::io;

struct NoListener;

impl std::fmt::Display for NoListener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("test")
    }
}

impl crate::network::Listener for NoListener {
    fn try_accept(
        &mut self,
    ) -> io::Result<Option<(protocol::Request, crate::network::ConductorStream)>> {
        Ok(None)
    }
}

#[test]
fn recovered_tempo_is_announced_before_the_first_handoff() {
    let tempo = 85;
    let conductor =
        Conductor::new(Box::new(NoListener), "hey_jude", tempo, "existing", None).unwrap();
    assert_eq!(conductor.song.tempo.percent(), tempo);
    assert_eq!(conductor.announcement.state.tempo.value(), tempo);
}

fn playing() -> Conductor {
    let mut conductor = Conductor::for_test(Box::new(NoListener));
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
        match action {
            Action::Stop => assert!(matches!(conductor.playback, Playback::Stopped)),
            _ => assert!(
                matches!(conductor.playback, Playback::Paused { offset_us } if offset_us == position)
            ),
        }
    }
}

#[test]
fn queued_song_preserves_pending_pause() {
    let mut c = playing();
    c.handle_action(Action::Pause, Schedule::LoopBoundary)
        .unwrap();
    let deadline = c.scheduled_handoff.as_ref().unwrap().time_us;
    assert_eq!(deadline % c.song.loop_length_us(), 0);
    assert!(matches!(c.playback, Playback::Paused { offset_us: 0 }));
    c.handle_action(Action::NextSong, Schedule::NextNote)
        .unwrap();
    assert_eq!(c.scheduled_handoff.as_ref().unwrap().time_us, deadline);
    assert_eq!(c.next_song.unwrap().schedule, Schedule::NextNote);
}

#[test]
fn tempo_change_uses_the_old_clock_then_resumes_at_the_same_beat() {
    let mut c = playing();
    let old = SessionSong::load("hey_jude", None).unwrap();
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
    use engine::config::MAX_PROJECT_FILE_BYTES;
    use protocol::Command;
    use std::os::unix::net::UnixStream;
    let mut c = playing();
    let (mut client, server) = UnixStream::pair().unwrap();
    let player = std::thread::spawn(move || {
        protocol::handshake(&mut client, 2, Schedule::NextNote).unwrap();
        protocol::receive_song(&mut client, MAX_PROJECT_FILE_BYTES).unwrap();
        loop {
            match Command::read(&mut client).unwrap() {
                Command::Volume(_) | Command::BandState(_) | Command::Rediscover => {}
                Command::ReplaceSong => {
                    protocol::receive_song(&mut client, MAX_PROJECT_FILE_BYTES).unwrap();
                    protocol::send_ready(&mut client).unwrap();
                }
                Command::AssignTracks(_) => protocol::send_ready(&mut client).unwrap(),
                Command::ReadClock => protocol::send_clock(&mut client, 1_000_000, false).unwrap(),
                Command::Schedule { beat, .. } => return beat,
                _ => panic!("Unexpected player command"),
            }
        }
    });
    c.accept_connection(Box::new(server)).unwrap();
    c.band.players[0].membership = Membership::Playing;
    let old = SessionSong::load("hey_jude", None).unwrap();
    c.queue_song("dammit", Schedule::NextBeat, std::time::Duration::ZERO)
        .unwrap();
    c.apply_song_change().unwrap();
    assert_eq!(player.join().unwrap(), 0.0);
    let deadline = c.scheduled_handoff.unwrap().time_us;
    let position = deadline % old.loop_length_us();
    assert_eq!(old.offset_us(old.beat_at(position).round()), position);
    assert_eq!(c.playback.position_at(deadline, &c.song), 0);
}

#[test]
fn slower_clock_preserves_position_and_schedules_the_next_prelude_note() {
    let mut song = SessionSong::load("bwv_847", None).unwrap();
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
#[test]
fn paused_departure_releases_the_player_id_without_an_audio_confirmation() {
    let mut c = playing();
    c.playback = Playback::Stopped;
    for _ in 0..2 {
        let mut bytes = protocol::HELLO.to_vec();
        bytes.extend([2, b'N', 100]);
        c.accept_connection(Box::new(io::Cursor::new(bytes)))
            .unwrap();
    }
    c.band.active_ids = vec![1, 2];
    for player in &mut c.band.players {
        player.membership = Membership::Playing;
    }
    c.band.remove_player(2).unwrap();
    let duplicate = c.band.remove_player(2).unwrap_err();
    assert!(duplicate.to_string().contains("already leaving"));
    c.band.finish_departures(false);
    assert_eq!(c.band.active_ids, vec![1]);
    assert_eq!(c.band.players.len(), 1);
    assert!(c.band.needs_assignment);
}

#[cfg(unix)]
#[test]
fn bandmate_controls_both_boundaries_and_dropped_connections_redistribute() {
    use protocol::Command;
    use std::{
        os::unix::net::UnixStream,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        thread,
    };
    let mut c = playing();
    let leaving = Arc::new(AtomicBool::new(false));
    let mut workers = Vec::new();
    for schedule in [
        Schedule::Immediate,
        Schedule::LoopBoundary,
        Schedule::NextBeat,
    ] {
        let (mut client, server) = UnixStream::pair().unwrap();
        let flag = leaving.clone();
        workers.push(thread::spawn(move || {
            let (id, _) = protocol::handshake(&mut client, 2, schedule).unwrap();
            protocol::receive_song(&mut client, engine::config::MAX_PROJECT_FILE_BYTES).unwrap();
            let mut held = false;
            loop {
                match Command::read(&mut client).unwrap() {
                    Command::AssignTracks(_) => protocol::send_ready(&mut client).unwrap(),
                    Command::ReadClock => protocol::send_clock(
                        &mut client,
                        1_000_000,
                        id == 2 && flag.load(Ordering::Acquire),
                    )
                    .unwrap(),
                    Command::Schedule { beat, .. } => {
                        if id == 2 {
                            assert_eq!(beat, 0.0);
                        }
                        if id == 3 {
                            return;
                        }
                    }
                    Command::Hold { .. } => held = true,
                    Command::ConfirmAssignment => {
                        protocol::send_applied(&mut client, true).unwrap()
                    }
                    Command::EndSession => {
                        protocol::session::acknowledge_end(&mut client).unwrap();
                        assert_eq!(held, id == 2);
                        return;
                    }
                    Command::Volume(_) => {}
                    _ => panic!("Unexpected command"),
                }
            }
        }));
        c.accept_connection(Box::new(server)).unwrap();
        if c.band.players.len() == 1 {
            c.band.players[0].membership = Membership::Playing;
        }
        if c.band.players.len() == 2 {
            c.update_assignments().unwrap();
        }
    }
    for departing in [false, true] {
        if departing {
            leaving.store(true, Ordering::Release);
            c.check_connections().unwrap();
        }
        c.update_assignments().unwrap();
        let handoff = c.scheduled_handoff.as_mut().unwrap();
        assert_eq!(handoff.player_ids, vec![1, 2]);
        assert_eq!(handoff.time_us % c.song.loop_length_us(), 0);
        handoff.time_us = 0;
        c.confirm_handoff().unwrap();
    }
    assert_eq!(c.band.active_ids, vec![1]);
    c.update_assignments().unwrap();
    workers.pop().unwrap().join().unwrap();
    c.band
        .contact_players("heartbeat", |p| p.heartbeat(true))
        .unwrap();
    assert!(c.band.needs_assignment);
    c.scheduled_handoff.as_mut().unwrap().time_us = 0;
    c.confirm_handoff().unwrap();
    c.update_assignments().unwrap();
    assert_eq!(c.scheduled_handoff.unwrap().player_ids, vec![1]);
    c.band.players[0].end_session().unwrap();
    for worker in workers {
        worker.join().unwrap();
    }
}

fn connect_players(
    count: usize,
    disconnect_on_sync: Option<u8>,
) -> (Conductor, Vec<std::thread::JoinHandle<Vec<Vec<u8>>>>) {
    use crate::network::{FigurineConnector, TcpConnector};
    use protocol::Command;
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let endpoint = TcpConnector::new("127.0.0.1:0".parse().unwrap())
        .listen_for_connections()
        .unwrap();
    let address = endpoint.listener.to_string().parse().unwrap();
    let mut conductor = Conductor::for_test(endpoint.listener);
    let workers = (0..count)
        .map(|_| {
            thread::spawn(move || {
                let mut client = TcpConnector::new(address)
                    .connect_to_conductor()
                    .unwrap()
                    .stream;
                let (id, _) = protocol::handshake(&mut client, 2, Schedule::NextNote).unwrap();
                protocol::receive_song(&mut client, engine::config::MAX_PROJECT_FILE_BYTES)
                    .unwrap();
                let mut assignments = Vec::new();
                let mut polls_remaining = 0;
                loop {
                    match Command::read(&mut client).unwrap() {
                        Command::Version | Command::Reload(_) => {
                            panic!("legacy player received version probe")
                        }
                        Command::AssignTracks(tracks) => {
                            assignments.push(tracks);
                            protocol::send_ready(&mut client).unwrap();
                        }
                        Command::ReadClock if disconnect_on_sync == Some(id) => return assignments,
                        Command::ReadClock => {
                            protocol::send_clock(&mut client, 1_000_000, false).unwrap()
                        }
                        Command::Schedule { .. } | Command::Hold { .. } => {
                            // One player needs an extra poll before audio applies the change.
                            polls_remaining = if id == 2 { 2 } else { 1 };
                        }
                        Command::ConfirmAssignment => {
                            assert!(polls_remaining > 0, "repeated confirmation for player {id}");
                            polls_remaining -= 1;
                            protocol::send_applied(&mut client, polls_remaining == 0).unwrap()
                        }
                        Command::EndSession => {
                            protocol::session::acknowledge_end(&mut client).unwrap();
                            return assignments;
                        }
                        Command::Volume(_) | Command::BandState(_) | Command::Rediscover => {}
                        Command::ReplaceSong => panic!("Unexpected song change"),
                    }
                }
            })
        })
        .collect::<Vec<_>>();
    let deadline = Instant::now() + Duration::from_secs(5);
    while conductor.band.players.len() < workers.len() {
        conductor.accept_pending_connection().unwrap();
        assert!(Instant::now() < deadline, "players failed to connect");
        thread::yield_now();
    }
    conductor.update_assignments().unwrap();
    (conductor, workers)
}

#[test]
fn disconnect_during_sync_is_repaired_before_play() {
    let (mut conductor, workers) = connect_players(2, Some(2));
    conductor
        .handle_action(Action::Play, Schedule::Immediate)
        .unwrap();
    assert_eq!(conductor.scheduled_handoff.unwrap().player_ids, [1]);
    assert!(!conductor.band.needs_assignment);
    conductor.band.end_session().unwrap();
    let parts: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    let survivor = parts.iter().find(|history| history.len() == 2).unwrap();
    let mut restored = survivor[1].clone();
    restored.sort_unstable();
    let mut expected: Vec<_> = conductor.song.tracks.iter().map(|t| t.id).collect();
    expected.sort_unstable();
    assert_eq!(restored, expected);
}

#[test]
fn concurrent_players_reuse_prepared_parts_and_keep_them_after_pause() {
    use std::time::{Duration, Instant};
    let (mut conductor, workers) = connect_players(3, None);
    for action in [Action::Play, Action::Pause, Action::Play] {
        conductor
            .handle_action(action, Schedule::Immediate)
            .unwrap();
        conductor.scheduled_handoff.as_mut().unwrap().time_us = 0;
        let deadline = Instant::now() + Duration::from_secs(2);
        while conductor.scheduled_handoff.is_some() {
            conductor.confirm_handoff().unwrap();
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(conductor.band.active_ids.len(), 3);
    }
    conductor.band.end_session().unwrap();
    for worker in workers {
        let parts = worker.join().unwrap();
        assert_eq!(parts.len(), 2, "prepare once initially and once on resume");
        assert!(!parts[0].is_empty());
        assert_eq!(parts[0], parts[1]);
    }
}

#[test]
fn next_note_ignores_parts_excluded_by_solo() {
    let mut song = SessionSong::load("hey_jude", None).unwrap();
    song.score.tracks.truncate(2);
    for (index, track) in song.score.tracks.iter_mut().enumerate() {
        track.solo = index == 1;
        track.events.truncate(1);
        track.events[0].position_beats = (index + 1) as f64;
    }
    assert_eq!(
        song.handoff(Schedule::NextNote, 0, 0),
        (song.offset_us(2.0), 2.0)
    );
}

#[test]
fn status_distinguishes_pause_at_loop_start_from_stop() {
    let mut c = playing();
    c.handle_action(Action::Pause, Schedule::LoopBoundary)
        .unwrap();
    c.scheduled_handoff.as_mut().unwrap().time_us = 0;
    c.confirm_handoff().unwrap();
    assert!(c.status().contains("Playback: Paused"));
    c.handle_action(
        Action::Tempo(TempoPercent::new(80).unwrap()),
        Schedule::Immediate,
    )
    .unwrap();
    assert!(c.status().contains("Playback: Paused"));
    c.handle_action(Action::Stop, Schedule::Immediate).unwrap();
    assert!(c.status().contains("Playback: Stopped"));
}
