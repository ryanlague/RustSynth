//! Exercise player and controller connections without opening sockets.
mod fixtures;
mod recovery;

use super::*;
use crate::{
    player::PlayerSession,
    runtime::{Figurine, Role},
};
use fixtures::{MemoryStream, MockConnector};
use std::{io::Read, sync::atomic::Ordering};

#[test]
fn bandmate_uses_injected_connector_and_reports_bad_welcome() {
    let connector = MockConnector {
        reply: b"WELCOME\n\0\x01",
        ..Default::default()
    };
    let sent = connector.sent.clone();
    let figurine = Figurine::new(
        "Wren".parse().unwrap(),
        Box::new(ExistingNetwork),
        Box::new(connector),
        Box::new(crate::input::RemoteOnly),
    );
    let error = figurine
        .run(Role::Bandmate {
            schedule: protocol::Schedule::NextNote,
        })
        .unwrap_err();
    assert_eq!(error.to_string(), "Invalid player identity");
    assert_eq!(*sent.lock().unwrap(), b"HELOD\n\x02N");
}

#[test]
fn player_and_buttons_work_over_fragmented_non_tcp_streams() {
    let connector = MockConnector {
        reply: b"WELCOME\n\x03\x02",
        ..Default::default()
    };
    let link = connector.connect_to_conductor().unwrap();
    let player = PlayerSession::join(
        link.stream,
        "Wren".parse().unwrap(),
        protocol::Schedule::NextBeat,
    )
    .unwrap();
    assert_eq!(player.name.to_string(), "Wren 2");
    link.controller.toggle().unwrap();
    link.controller.change_song("dammit").unwrap();
    assert_eq!(
        *connector.sent.lock().unwrap(),
        b"HELOD\n\x02BPLAY1\nTSONG1\n\x06dammit"
    );
}

#[test]
fn injected_buttons_can_play_and_repeated_exit_disconnects_only_once() {
    struct TestButtons(usize);

    impl crate::input::InputSource for TestButtons {
        fn start(
            &mut self,
            controller: Controller,
            exit: crate::input::ExitCallback,
        ) -> io::Result<()> {
            controller.play().unwrap();
            for _ in 0..self.0 {
                exit();
            }
            Ok(())
        }
    }

    for presses in [1, 2, 3] {
        let connector = MockConnector {
            reply: b"WELCOME\n\x03\x02",
            ..Default::default()
        };
        let disconnects = connector.disconnects.clone();
        let sent = connector.sent.clone();
        let figurine = Figurine::new(
            "Wren".parse().unwrap(),
            Box::new(ExistingNetwork),
            Box::new(connector),
            Box::new(TestButtons(presses)),
        );
        let result = figurine.run(Role::Bandmate {
            schedule: protocol::Schedule::NextNote,
        });
        // The mock ends before supplying a song. Only a forced exit suppresses that error.
        assert_eq!(result.is_err(), presses == 1);
        assert_eq!(
            disconnects.load(Ordering::Relaxed),
            usize::from(presses > 1)
        );
        assert_eq!(*sent.lock().unwrap(), b"HELOD\n\x02NPLAY1\nP");
    }
}

fn controller_with_reply(reply: &'static [u8]) -> Controller {
    Controller::with_connector(move || {
        Ok(Box::new(MemoryStream {
            reply,
            sent: Default::default(),
        }))
    })
}

#[test]
fn lost_reply_is_distinct_from_a_rejected_request() {
    let error = controller_with_reply(b"\0")
        .end_session()
        .unwrap_err()
        .to_string();
    assert!(error.contains("outcome unknown"), "{error}");
    let error = controller_with_reply(b"\0\x04oops")
        .end_session()
        .unwrap_err()
        .to_string();
    assert_eq!(error, "oops");
}

#[test]
fn listing_handles_fragmentation_empty_results_and_conductor_errors() {
    use controller::Category;
    assert_eq!(
        controller_with_reply(b"\0\0\0\x09Wren\nLark")
            .list(Category::Characters)
            .unwrap(),
        ["Wren", "Lark"]
    );
    assert!(
        controller_with_reply(&[0; 4])
            .list(Category::Bands)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        controller_with_reply(b"\0\x04oops")
            .list(Category::Songs)
            .unwrap_err()
            .to_string(),
        "oops"
    );
    assert!(
        controller_with_reply(b"\0\0\0\x04abc")
            .list(Category::Songs)
            .is_err()
    );
}

#[test]
fn timing_overrides_leave_subsequent_requests_unchanged() {
    use protocol::{
        Schedule, song_change,
        transport::{self, Action, TempoPercent},
    };
    let connector = MockConnector::default();
    let c = connector.connect_to_conductor().unwrap().controller;
    c.at(Schedule::NextBeat).change_song("dammit").unwrap();
    c.at(Schedule::LoopBoundary).next_song().unwrap();
    c.next_song().unwrap();
    c.at(Schedule::LoopBoundary).tempo(80).unwrap();
    c.pause().unwrap();
    c.previous_song().unwrap();
    c.change_song("hey_jude").unwrap();

    let sent = connector.sent.lock().unwrap();
    let mut bytes = sent.as_slice();
    let mut greeting = [0; 6];
    bytes.read_exact(&mut greeting).unwrap();
    assert_eq!(
        song_change::read_request(&mut bytes, &greeting).unwrap(),
        ("dammit".into(), Schedule::NextBeat)
    );
    for expected in [
        (Action::NextSong, Schedule::LoopBoundary),
        (Action::NextSong, Schedule::Immediate),
        (
            Action::Tempo(TempoPercent::new(80).unwrap()),
            Schedule::LoopBoundary,
        ),
        (Action::Pause, Schedule::Immediate),
        (Action::PreviousSong, Schedule::Immediate),
    ] {
        bytes.read_exact(&mut greeting).unwrap();
        assert_eq!(
            transport::read_request(&mut bytes, &greeting).unwrap(),
            expected
        );
    }
    bytes.read_exact(&mut greeting).unwrap();
    assert_eq!(&greeting, song_change::GREETING);
    assert_eq!(
        song_change::read_request(&mut bytes, &greeting).unwrap(),
        ("hey_jude".into(), Schedule::Immediate)
    );
    assert!(bytes.is_empty());
}
