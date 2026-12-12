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

    fn connect_local_player(&self) -> io::Result<(Stream, Stream)> {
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
        Box::new(connector),
        Box::new(crate::input::RemoteOnly),
    );
    let error = figurine.run(Role::Bandmate).unwrap_err();
    assert_eq!(error.to_string(), "Invalid player identity");
    assert_eq!(*sent.lock().unwrap(), b"HELOA\n\x02");
}

#[test]
fn player_and_buttons_work_over_fragmented_non_tcp_streams() {
    let connector = MockConnector {
        reply: b"WELCOME\n\x03\x02",
        ..Default::default()
    };
    let link = connector.connect_to_conductor().unwrap();
    let player = PlayerSession::join(link.stream, "Wren".parse().unwrap()).unwrap();
    assert_eq!(player.name.to_string(), "Wren 2");
    link.controller.toggle().unwrap();
    link.controller.change_song("dammit").unwrap();
    assert_eq!(
        *connector.sent.lock().unwrap(),
        b"HELOA\n\x02PLAY1\nTSONG1\n\x06dammit"
    );
}

#[test]
fn injected_buttons_can_play_and_repeated_exit_disconnects_only_once() {
    struct TestButtons;

    impl crate::input::InputSource for TestButtons {
        fn start(
            &mut self,
            controller: Controller,
            exit: crate::input::ExitCallback,
        ) -> io::Result<()> {
            controller.play().unwrap();
            exit();
            exit();
            Ok(())
        }
    }

    let connector = MockConnector {
        reply: b"WELCOME\n\x03\x02",
        ..Default::default()
    };
    let disconnects = connector.disconnects.clone();
    let sent = connector.sent.clone();
    let figurine = Figurine::new(
        "Wren".parse().unwrap(),
        Box::new(connector),
        Box::new(TestButtons),
    );
    figurine.run(Role::Bandmate).unwrap();
    assert_eq!(disconnects.load(Ordering::Relaxed), 1);
    assert_eq!(*sent.lock().unwrap(), b"HELOA\n\x02PLAY1\nP");
}
