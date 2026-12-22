use super::*;
use crate::{figurine::Figurine, player::PlayerSession, role::Role};
use std::{
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

/// Simulate a device that can transfer only one byte at a time.
struct MemoryStream {
    reply: &'static [u8],
    sent: Arc<Mutex<Vec<u8>>>,
}

impl Read for MemoryStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let size = buf.len().min(1);
        self.reply.read(&mut buf[..size])
    }
}

impl Write for MemoryStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let size = bytes.len().min(1);
        self.sent.lock().unwrap().extend_from_slice(&bytes[..size]);
        Ok(size)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct MockConnector {
    disconnects: Arc<AtomicUsize>,
    reply: &'static [u8],
    sent: Arc<Mutex<Vec<u8>>>,
}

impl FigurineConnector for MockConnector {
    fn connect_to_conductor(&self) -> io::Result<BandmateConnection> {
        let sent = self.sent.clone();
        let disconnects = self.disconnects.clone();
        Ok(BandmateConnection {
            stream: Box::new(MemoryStream {
                reply: self.reply,
                sent: sent.clone(),
            }),
            disconnect: Box::new(move || {
                disconnects.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }),
            controller: Controller::with_connector(move || {
                Ok(Box::new(MemoryStream {
                    reply: &[0, 0],
                    sent: sent.clone(),
                }))
            }),
        })
    }

    fn listen_for_connections(&self) -> io::Result<ConductorEndpoint> {
        panic!("a bandmate must not listen for players")
    }

    fn connect_local_player(&self) -> io::Result<(Stream, ConductorStream)> {
        panic!("a bandmate must not open a local player")
    }
}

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
    assert_eq!(*sent.lock().unwrap(), b"HELOC\n\x02N");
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
        b"HELOC\n\x02BPLAY1\nTSONG1\n\x06dammit"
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
        assert_eq!(*sent.lock().unwrap(), b"HELOC\n\x02NPLAY1\nP");
    }
}

#[test]
fn listing_handles_fragmentation_empty_results_and_conductor_errors() {
    use controller::Category;
    fn client(reply: &'static [u8]) -> Controller {
        Controller::with_connector(move || {
            Ok(Box::new(MemoryStream {
                reply,
                sent: Default::default(),
            }))
        })
    }
    assert_eq!(
        client(b"\0\0\0\x09Wren\nLark")
            .list(Category::Characters)
            .unwrap(),
        ["Wren", "Lark"]
    );
    assert!(client(&[0; 4]).list(Category::Bands).unwrap().is_empty());
    assert_eq!(
        client(b"\0\x04oops")
            .list(Category::Songs)
            .unwrap_err()
            .to_string(),
        "oops"
    );
    assert!(client(b"\0\0\0\x04abc").list(Category::Songs).is_err());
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
    c.at(Schedule::Immediate).next_song().unwrap();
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
        (Action::NextSong, Schedule::Immediate),
        (
            Action::Tempo(TempoPercent::new(80).unwrap()),
            Schedule::LoopBoundary,
        ),
        (Action::Pause, Schedule::Immediate),
        (Action::PreviousSong, Schedule::LoopBoundary),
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
        ("hey_jude".into(), Schedule::LoopBoundary)
    );
    assert!(bytes.is_empty());
}
