//! Accept and assemble opening requests without stalling established sessions.
use super::configure_conductor_stream;
use crate::{
    config::{CONNECTION_TIMEOUT, MAX_PENDING_REQUESTS},
    network::{ConductorStream, Listener},
};
use protocol::Request;
use std::{
    collections::VecDeque,
    fmt,
    io::{self, Read},
    net::{SocketAddr, TcpListener, TcpStream},
    time::Instant,
};

pub(super) struct TcpSessionListener {
    listener: TcpListener,
    pending: VecDeque<Pending>,
    pub(super) address: SocketAddr,
}

impl TcpSessionListener {
    pub(super) fn bind(address: SocketAddr) -> io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            address: listener.local_addr()?,
            listener,
            pending: VecDeque::new(),
        })
    }
}

impl fmt::Display for TcpSessionListener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.address.fmt(f)
    }
}

/// Accumulate one bounded opening message without blocking the conductor.
struct Pending {
    stream: TcpStream,
    deadline: Instant,
    bytes: [u8; Request::MAX_BYTES],
    len: usize,
}

impl Pending {
    fn new(stream: TcpStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            deadline: Instant::now() + CONNECTION_TIMEOUT,
            bytes: [0; Request::MAX_BYTES],
            len: 0,
        })
    }

    fn poll(&mut self) -> io::Result<Option<Request>> {
        if Instant::now() >= self.deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Initial request timed out",
            ));
        }
        match self.stream.read(&mut self.bytes[self.len..]) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Disconnected during initial request",
                ));
            }
            Ok(n) => self.len += n,
            Err(e) if super::poll_again(&e) => return Ok(None),
            Err(e) => return Err(e),
        }
        match Request::read(&mut &self.bytes[..self.len]) {
            Ok(request) => Ok(Some(request)),
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && self.len < self.bytes.len() => {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}

impl Listener for TcpSessionListener {
    fn try_accept(&mut self) -> io::Result<Option<(Request, ConductorStream)>> {
        match self.listener.accept() {
            Ok((stream, _)) if self.pending.len() < MAX_PENDING_REQUESTS => {
                match Pending::new(stream) {
                    Ok(connection) => self.pending.push_back(connection),
                    Err(e) => log::warn!("Could not open connection: {e}"),
                }
            }
            Ok((_, peer)) => log::warn!("Too many incomplete requests, dropping {peer}"),
            Err(e) if super::poll_again(&e) || e.kind() == io::ErrorKind::ConnectionAborted => {}
            Err(e) => return Err(e),
        }
        for _ in 0..self.pending.len() {
            let mut connection = self.pending.pop_front().expect("queued request");
            match connection.poll() {
                Ok(None) => self.pending.push_back(connection),
                Ok(Some(request)) => match configure_conductor_stream(connection.stream) {
                    Ok(stream) => return Ok(Some((request, stream))),
                    Err(e) => log::warn!("Could not configure connection: {e}"),
                },
                Err(e) => {
                    log::warn!("Connection failed: {e}");
                    if e.kind() == io::ErrorKind::InvalidData {
                        // Best effort on the nonblocking socket. The client may already be gone.
                        let _ = protocol::reply(&mut connection.stream, Err(e.into()));
                    }
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::super::open_player_stream;
    use super::*;
    use std::{io::Write, net::Ipv4Addr};

    fn listen() -> TcpSessionListener {
        TcpSessionListener::bind((Ipv4Addr::LOCALHOST, 0).into()).unwrap()
    }

    fn next(listener: &mut TcpSessionListener) -> Request {
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if let Some((request, _)) = listener.try_accept().unwrap() {
                return request;
            }
            assert!(Instant::now() < deadline, "request stalled");
            std::thread::yield_now();
        }
    }

    #[test]
    fn partial_requests_do_not_block_other_players_or_controls() {
        let mut listener = listen();
        let mut slow = open_player_stream(listener.address).unwrap();
        slow.write_all(protocol::HELLO).unwrap();
        assert!(listener.try_accept().unwrap().is_none());
        let mut song = open_player_stream(listener.address).unwrap();
        song.write_all(b"SONG2\nB\x06dam").unwrap();
        assert!(listener.try_accept().unwrap().is_none());
        let mut control = open_player_stream(listener.address).unwrap();
        control.write_all(b"PLAY1\nP").unwrap();
        assert!(matches!(
            next(&mut listener),
            Request::Transport(protocol::transport::Action::Play, _)
        ));
        song.write_all(b"mit").unwrap();
        assert!(
            matches!(next(&mut listener),Request::Song(name,protocol::Schedule::NextBeat) if name=="dammit")
        );
        slow.write_all(&[2, b'N', 100]).unwrap();
        assert!(matches!(
            next(&mut listener),
            Request::Join(2, protocol::Schedule::NextNote, _, None)
        ));
    }

    #[test]
    fn expired_and_aborted_handshakes_release_their_slots() {
        let mut listener = listen();
        let mut slow = open_player_stream(listener.address).unwrap();
        slow.write_all(b"HEL").unwrap();
        // A successful connect can precede readiness on a nonblocking listener.
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while listener.pending.is_empty() {
            assert!(listener.try_accept().unwrap().is_none());
            assert!(Instant::now() < deadline, "partial handshake never arrived");
            std::thread::yield_now();
        }
        listener.pending.front_mut().unwrap().deadline = Instant::now();
        assert!(listener.try_accept().unwrap().is_none());
        assert!(listener.pending.is_empty());
        for _ in 0..3 {
            let mut aborted = open_player_stream(listener.address).unwrap();
            aborted.write_all(b"SONG").unwrap();
            drop(aborted);
            let mut valid = open_player_stream(listener.address).unwrap();
            valid.write_all(b"LIST1\nS").unwrap();
            assert!(matches!(
                next(&mut listener),
                Request::List(protocol::catalog::Category::Songs)
            ));
        }
    }
}
