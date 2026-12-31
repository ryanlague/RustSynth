//! Exercise the real TCP controller, listener and conductor without an audio device.
use super::*;
use crate::config::DEFAULT_TEMPO_PERCENT;
use crate::network::{FigurineConnector, Stream, TcpConnector};
use protocol::Command;
use std::time::Duration;

fn player(mut stream: Stream, acknowledge: bool) -> Vec<Vec<u8>> {
    protocol::handshake(&mut stream, 2, Schedule::Immediate).unwrap();
    protocol::receive_song(&mut stream, engine::config::MAX_PROJECT_FILE_BYTES).unwrap();
    let mut assignments = Vec::new();
    loop {
        match Command::read(&mut stream).unwrap() {
            Command::Version | Command::Reload(_) => panic!("legacy player received version probe"),
            Command::ReadClock => protocol::send_clock(&mut stream, 1_000_000, false).unwrap(),
            Command::AssignTracks(ids) => {
                assignments.push(ids);
                protocol::send_ready(&mut stream).unwrap();
            }
            Command::Hold { .. } | Command::Schedule { .. } => {}
            Command::ConfirmAssignment => protocol::send_applied(&mut stream, true).unwrap(),
            Command::EndSession => {
                if acknowledge {
                    protocol::session::acknowledge_end(&mut stream).unwrap();
                } else {
                    // Remain connected until the conductor's shared deadline expires.
                    let mut byte = [0];
                    assert_eq!(stream.read(&mut byte).unwrap(), 0);
                }
                return assignments;
            }
            Command::Volume(_) | Command::BandState(_) | Command::Rediscover => {}
            Command::ReplaceSong => panic!("unexpected song change"),
        }
    }
}

#[test]
fn remote_controls_handle_duplicate_players_and_orderly_departure() {
    let connector = TcpConnector::new("127.0.0.1:0".parse().unwrap());
    let endpoint = connector.listen_for_connections().unwrap();
    let address = endpoint.listener.to_string().parse().unwrap();
    let controller = endpoint.controller;
    let conductor = Conductor::for_test(endpoint.listener);
    let (client, local) = connector.connect_local_player().unwrap();
    let local_worker = thread::spawn(move || player(client, true));
    let remote = TcpConnector::new(address).connect_to_conductor().unwrap();
    let remote_worker = thread::spawn(move || player(remote.stream, true));
    let deadline = Instant::now() + Duration::from_secs(8);
    let operator = thread::spawn(move || {
        let status = loop {
            let status = controller.status().unwrap();
            if status.contains("Wren 2") {
                break status;
            }
            assert!(Instant::now() < deadline);
        };
        assert!(
            controller
                .version(false)
                .unwrap()
                .contains("Playback protocol")
        );
        assert!(controller.version(true).unwrap().contains("Wren 2"));
        for field in [
            "hey_jude",
            "Stopped",
            &format!("{}%", DEFAULT_TEMPO_PERCENT),
            "existing",
            "Conductor",
            "Bandmate",
            "127.0.0.1",
            "Ready",
        ] {
            assert!(status.contains(field), "{status}");
        }
        assert!(controller.remove_player(1).is_err());
        assert!(controller.remove_player(99).is_err());
        controller.play().unwrap();
        controller.remove_player(2).unwrap();
        loop {
            let status = controller.status().unwrap();
            if !status.contains("Wren 2") {
                assert!(status.contains("Playing"));
                break;
            }
            assert!(Instant::now() < deadline);
        }
        controller.end_session().unwrap();
    });
    conductor
        .host(local, || Instant::now() >= deadline)
        .unwrap();
    operator.join().unwrap();
    let parts = local_worker.join().unwrap();
    let mut initial = parts.first().unwrap().clone();
    let mut restored = parts.last().unwrap().clone();
    initial.sort_unstable();
    restored.sort_unstable();
    assert_eq!(initial, restored);
    assert!(!remote_worker.join().unwrap().is_empty());
}

#[test]
fn controller_reports_silent_player_after_shutdown_deadline() {
    let connector = TcpConnector::new("127.0.0.1:0".parse().unwrap());
    let endpoint = connector.listen_for_connections().unwrap();
    let controller = endpoint.controller;
    let conductor = Conductor::for_test(endpoint.listener);
    let (client, local) = connector.connect_local_player().unwrap();
    let worker = thread::spawn(move || player(client, false));
    let address = conductor.listener.to_string().parse().unwrap();
    let remote = TcpConnector::new(address).connect_to_conductor().unwrap();
    let responsive = thread::spawn(move || player(remote.stream, true));
    let started = Instant::now();
    let deadline = started + crate::config::SESSION_END_TIMEOUT + Duration::from_secs(2);
    let operator = thread::spawn(move || {
        while !controller.status().unwrap().contains("Wren 2") {
            assert!(Instant::now() < deadline);
        }
        controller.end_session().unwrap_err().to_string()
    });
    conductor
        .host(local, || Instant::now() >= deadline)
        .unwrap();
    let error = operator.join().unwrap();
    assert!(error.ends_with("from Wren"), "{error}");
    responsive.join().unwrap();
    assert!(started.elapsed() >= crate::config::SESSION_END_TIMEOUT);
    assert!(Instant::now() < deadline);
    worker.join().unwrap();
}

#[test]
fn losing_the_candidate_during_song_delivery_keeps_the_previous_owner_and_song() {
    use engine::{character::Character, config::MAX_PROJECT_FILE_BYTES};

    let connector = TcpConnector::new("127.0.0.1:0".parse().unwrap());
    let endpoint = connector.listen_for_connections().unwrap();
    let linnet: Character = "Linnet".parse().unwrap();
    let thrush: Character = "Thrush".parse().unwrap();
    let mut conductor = Conductor::new(
        endpoint.listener,
        "bwv_847",
        DEFAULT_TEMPO_PERCENT,
        "existing",
        Some(linnet),
    )
    .unwrap();
    let mut workers = Vec::new();
    for character in [linnet, thrush] {
        let (mut client, server) = connector.connect_local_player().unwrap();
        workers.push(thread::spawn(move || {
            protocol::handshake(&mut client, character.wire_id(), Schedule::Immediate).unwrap();
            protocol::receive_song(&mut client, MAX_PROJECT_FILE_BYTES).unwrap();
            while let Ok(command) = Command::read(&mut client) {
                match command {
                    Command::ReplaceSong => {
                        protocol::receive_song(&mut client, MAX_PROJECT_FILE_BYTES).unwrap();
                        if character == thrush {
                            // Disconnect before acknowledging the new song.
                            return;
                        }
                        protocol::send_ready(&mut client).unwrap();
                    }
                    Command::AssignTracks(_) => protocol::send_ready(&mut client).unwrap(),
                    Command::Volume(_) => {}
                    Command::BandState(state) => assert_eq!(state.owner, linnet.wire_id()),
                    _ => panic!("unexpected command while stopped"),
                }
            }
        }));
        conductor.accept_connection(server).unwrap();
    }
    conductor.update_assignments().unwrap();
    conductor.transfer_leadership(2).unwrap();
    conductor.refresh_leadership().unwrap();
    assert_eq!(conductor.owner(), Some(linnet));
    assert_eq!(conductor.song.name, "bwv_847");
    assert_eq!(conductor.song.lead_player, Some(protocol::LOCAL_PLAYER_ID));
    drop(conductor);
    for worker in workers {
        worker.join().unwrap();
    }
}
