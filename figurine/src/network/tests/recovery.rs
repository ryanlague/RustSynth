//! Check retry limits, shutdown and cleanup after connection failures.
use super::fixtures::MockConnector;
use crate::{
    network::*,
    runtime::{Figurine, Role},
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn managed_bandmate_retries_wifi_and_tcp_then_stops_on_invalid_protocol() {
    use crate::input::{ExitCallback, InputSource};
    use std::time::Duration;
    struct DelayedWifi {
        attempts: usize,
        cleanup: Arc<AtomicUsize>,
    }
    impl NetworkProvider for DelayedWifi {
        fn retry_delay(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }
        fn init_network(&mut self) -> io::Result<()> {
            unreachable!()
        }
        fn join_network(&mut self) -> io::Result<()> {
            self.attempts += 1;
            assert!(self.attempts <= 5);
            if self.attempts == 1 {
                Err(io::ErrorKind::NotConnected.into())
            } else {
                Ok(())
            }
        }
        fn disconnect(&mut self) -> io::Result<()> {
            self.cleanup.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }
    struct FlakyConnector(Arc<AtomicUsize>);
    impl FigurineConnector for FlakyConnector {
        fn connect_to_conductor(&self) -> io::Result<BandmateConnection> {
            let reply = match self.0.fetch_add(1, Ordering::Relaxed) {
                0 => return Err(io::ErrorKind::ConnectionRefused.into()),
                // The conductor drops the link after the welcome, before sending a song.
                1 | 2 => b"WELCOME\n\x03\x02",
                _ => b"WELCOME\n\0\x01",
            };
            MockConnector {
                reply,
                ..Default::default()
            }
            .connect_to_conductor()
        }
        fn listen_for_connections(&self) -> io::Result<ConductorEndpoint> {
            unreachable!()
        }
        fn connect_local_player(&self) -> io::Result<(Stream, ConductorStream)> {
            unreachable!()
        }
    }
    struct Buttons(Arc<AtomicUsize>);
    impl InputSource for Buttons {
        fn start(&mut self, _: Controller, _: ExitCallback) -> io::Result<()> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }
    let cleanup = Arc::new(AtomicUsize::new(0));
    let attempts = Arc::new(AtomicUsize::new(0));
    let starts = Arc::new(AtomicUsize::new(0));
    let figurine = Figurine::new(
        "Wren".parse().unwrap(),
        Box::new(DelayedWifi {
            attempts: 0,
            cleanup: cleanup.clone(),
        }),
        Box::new(FlakyConnector(attempts.clone())),
        Box::new(Buttons(starts.clone())),
    );
    let error = figurine
        .run(Role::Bandmate {
            schedule: protocol::Schedule::NextNote,
        })
        .unwrap_err();
    assert_eq!(error.to_string(), "Invalid player identity");
    assert_eq!(attempts.load(Ordering::Relaxed), 4);
    assert_eq!(starts.load(Ordering::Relaxed), 1);
    assert_eq!(cleanup.load(Ordering::Relaxed), 1);
}

#[test]
fn shutdown_during_reconnection_cancels_the_wait_and_restores_wifi_once() {
    use std::sync::mpsc;
    use std::time::Duration;

    struct WaitingWifi {
        attempts: mpsc::Sender<()>,
        cleanup: Arc<AtomicUsize>,
    }
    impl NetworkProvider for WaitingWifi {
        fn retry_delay(&self) -> Option<Duration> {
            Some(Duration::from_secs(30))
        }
        fn init_network(&mut self) -> io::Result<()> {
            unreachable!()
        }
        fn join_network(&mut self) -> io::Result<()> {
            self.attempts.send(()).unwrap();
            Err(io::ErrorKind::NotConnected.into())
        }
        fn disconnect(&mut self) -> io::Result<()> {
            self.cleanup.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    let (tx, rx) = mpsc::channel();
    let cleanup = Arc::new(AtomicUsize::new(0));
    let figurine = Figurine::new(
        "Wren".parse().unwrap(),
        Box::new(WaitingWifi {
            attempts: tx,
            cleanup: cleanup.clone(),
        }),
        Box::new(MockConnector::default()),
        Box::new(crate::input::RemoteOnly),
    );
    let exit = figurine.exit_callback();
    let cancel = std::thread::spawn(move || {
        rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        exit();
    });
    let start = std::time::Instant::now();
    figurine
        .run(Role::Bandmate {
            schedule: protocol::Schedule::NextNote,
        })
        .unwrap();
    cancel.join().unwrap();
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(cleanup.load(Ordering::Relaxed), 1);
}

#[test]
fn expired_wifi_recovery_does_not_start_a_new_handshake() {
    struct SlowWifi;
    impl NetworkProvider for SlowWifi {
        fn retry_delay(&self) -> Option<std::time::Duration> {
            Some(std::time::Duration::from_secs(3))
        }
        fn init_network(&mut self) -> io::Result<()> {
            unreachable!()
        }
        fn join_network(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn disconnect(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let connector = MockConnector::default();
    let sent = connector.sent.clone();
    // Simulate the retry window having elapsed by the time Wi-Fi comes up.
    let figurine = Figurine::new(
        "Wren".parse().unwrap(),
        Box::new(SlowWifi),
        Box::new(connector),
        Box::new(crate::input::RemoteOnly),
    )
    .with_recovery_timeout(std::time::Duration::ZERO);
    let error = figurine
        .run(Role::Bandmate {
            schedule: protocol::Schedule::NextNote,
        })
        .unwrap_err();
    assert!(error.to_string().contains("recovery timed out"));
    assert!(sent.lock().unwrap().is_empty());
}
