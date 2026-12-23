//! A peer cannot extend a deadline by sending one byte at a time.
use crate::{config::PREPARE_TIMEOUT, network::ConductorIo};
use std::{
    io::{self, Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};

pub(super) struct Exchange {
    stream: TcpStream,
    deadline: Instant,
}

impl Exchange {
    pub fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            deadline: Instant::now() + PREPARE_TIMEOUT,
        }
    }

    fn remaining(&self) -> io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Player exchange timed out"))
    }

    fn nonblocking<T>(&self, operation: impl FnOnce(&TcpStream) -> io::Result<T>) -> io::Result<T> {
        self.stream.set_nonblocking(true)?;
        let result = operation(&self.stream);
        self.stream.set_nonblocking(false)?;
        result
    }
}

impl ConductorIo for Exchange {
    fn peer_ip(&self) -> Option<std::net::IpAddr> {
        self.stream.peer_addr().ok().map(|addr| addr.ip())
    }

    fn set_deadline(&mut self, deadline: Instant) {
        self.deadline = deadline;
    }

    fn has_reply(&mut self, bytes: usize) -> io::Result<bool> {
        match self.nonblocking(|socket| socket.peek(&mut [0; protocol::CLOCK_BYTES])) {
            Ok(0) => Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) if n >= bytes => Ok(true),
            Ok(_) => self.remaining().map(|_| false),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                self.remaining().map(|_| false)
            }
            Err(e) => Err(e),
        }
    }
}

impl Read for Exchange {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // The loop can poll late. Still accept a buffered reply without waiting.
        let Ok(remaining) = self.remaining() else {
            return self.nonblocking(|mut socket| socket.read(buf));
        };
        self.stream.set_read_timeout(Some(remaining))?;
        self.stream.read(buf)
    }
}

impl Write for Exchange {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.remaining()?))?;
        self.stream.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener};

    fn pair() -> (Exchange, TcpStream) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (Exchange::new(listener.accept().unwrap().0), peer)
    }

    #[test]
    fn partial_heartbeat_never_renews_the_deadline() {
        let (mut host, mut peer) = pair();
        assert!(!host.has_reply(protocol::CLOCK_BYTES).unwrap());
        peer.write_all(&[0]).unwrap();
        assert!(!host.has_reply(protocol::CLOCK_BYTES).unwrap());
        host.set_deadline(Instant::now());
        assert_eq!(
            host.has_reply(protocol::CLOCK_BYTES).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
    }

    #[test]
    fn polling_preserves_the_reply_for_the_protocol_reader() {
        let (mut host, mut peer) = pair();
        protocol::send_clock(&mut peer, 42, true).unwrap();
        while !host.has_reply(protocol::CLOCK_BYTES).unwrap() {
            std::thread::yield_now();
        }
        // A complete reply must remain readable even if the main loop ran late.
        host.set_deadline(Instant::now());
        assert_eq!(protocol::read_clock(&mut host).unwrap(), (42, true));
    }
}
