//! In-memory connections for fragmented reads, writes and forced disconnects.
use crate::network::*;
use std::{
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

/// Simulate a device that can transfer only one byte at a time.
pub(super) struct MemoryStream {
    pub(super) reply: &'static [u8],
    pub(super) sent: Arc<Mutex<Vec<u8>>>,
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
pub(super) struct MockConnector {
    pub(super) disconnects: Arc<AtomicUsize>,
    pub(super) reply: &'static [u8],
    pub(super) sent: Arc<Mutex<Vec<u8>>>,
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

impl ConductorIo for io::Cursor<Vec<u8>> {
    fn set_deadline(&mut self, _: Instant) {}
    fn has_reply(&mut self, _: usize) -> io::Result<bool> {
        Ok(true)
    }
}

#[cfg(unix)]
impl ConductorIo for std::os::unix::net::UnixStream {
    fn set_deadline(&mut self, _: Instant) {}
    fn has_reply(&mut self, _: usize) -> io::Result<bool> {
        Ok(true)
    }
}
