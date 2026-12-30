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
            Command::BandState(_) | Command::Rediscover => {}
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
