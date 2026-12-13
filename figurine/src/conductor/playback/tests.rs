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
fn queued_song_preserves_pending_pause() {
    let mut c = playing();
    c.handle_action(Action::Pause, Schedule::LoopBoundary)
        .unwrap();
    let deadline = c.scheduled_handoff.as_ref().unwrap().time_us;
    assert_eq!(deadline % c.song.loop_length_us(), 0);
    assert!(matches!(c.playback, Playback::Held { offset_us: 0 }));
    c.handle_action(Action::NextSong, Schedule::NextNote)
        .unwrap();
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
        protocol::handshake(&mut client, 2, Schedule::NextNote).unwrap();
        protocol::receive_song(&mut client, MAX_PROJECT_FILE_BYTES).unwrap();
        loop {
            match Command::read(&mut client).unwrap() {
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
    c.players[0].membership = Membership::Playing;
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
#[test]
fn paused_departure_releases_the_player_id_without_an_audio_confirmation() {
    let mut c = playing();
    c.playback = Playback::Held { offset_us: 0 };
    for _ in 0..2 {
        let mut bytes = protocol::HELLO.to_vec();
        bytes.extend([2, b'N']);
        c.accept_connection(Box::new(io::Cursor::new(bytes)))
            .unwrap();
    }
    c.active_ids = vec![1, 2];
    for player in &mut c.players {
        player.membership = Membership::Playing;
    }
    c.players[1].leave_requested = true;
    c.finish_departures();
    assert_eq!(c.active_ids, vec![1]);
    assert_eq!(c.players.len(), 1);
    assert!(c.needs_assignment);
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
            protocol::receive_song(
                &mut client,
                rust_synth_engine::config::MAX_PROJECT_FILE_BYTES,
            )
            .unwrap();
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
                        assert_eq!(held, id == 2);
                        return;
                    }
                    _ => panic!("Unexpected command"),
                }
            }
        }));
        c.accept_connection(Box::new(server)).unwrap();
        if c.players.len() == 1 {
            c.players[0].membership = Membership::Playing;
        }
        if c.players.len() == 2 {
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
    assert_eq!(c.active_ids, vec![1]);
    c.update_assignments().unwrap();
    workers.pop().unwrap().join().unwrap();
    c.contact_players("heartbeat", |p| p.read_clock().map(|_| ()))
        .unwrap();
    assert!(c.needs_assignment);
    c.scheduled_handoff.as_mut().unwrap().time_us = 0;
    c.confirm_handoff().unwrap();
    c.update_assignments().unwrap();
    assert_eq!(c.scheduled_handoff.unwrap().player_ids, vec![1]);
    c.players[0].end_session().unwrap();
    for worker in workers {
        worker.join().unwrap();
    }
}
