//! Connections carry an ordered, reliable byte stream. Only the adapter knows
//! how to establish a connection or interrupt a blocked read on its hardware.
mod linux_wifi;
mod pairing;
mod provider;
mod tcp;

pub(crate) use linux_wifi::{HOTSPOT_IP, LinuxWifi};
pub(crate) use pairing::StoredPairing;
pub(crate) use provider::{ExistingNetwork, NetworkProvider};

#[cfg(test)]
mod tests;
pub(crate) use tcp::TcpConnector;

use controller::Controller;
use std::{io, time::Instant};

pub(crate) type Stream = Box<dyn protocol::Connection>;
pub(crate) type DisconnectCallback = Box<dyn Fn() -> io::Result<()> + Send + Sync>;

pub(crate) trait FigurineConnector {
    fn connect_to_conductor(&self) -> io::Result<BandmateConnection>;
    fn listen_for_connections(&self) -> io::Result<ConductorEndpoint>;
    fn connect_local_player(&self) -> io::Result<(Stream, ConductorStream)>;
}

pub(crate) struct BandmateConnection {
    pub stream: Stream,
    pub disconnect: DisconnectCallback,
    pub controller: Controller,
}

pub(crate) struct ConductorEndpoint {
    pub listener: Box<dyn Listener>,
    pub controller: Controller,
}

pub(crate) trait Listener: std::fmt::Display {
    /// Return immediately with None when no player or controller is waiting.
    fn try_accept(&mut self) -> io::Result<Option<(protocol::Request, ConductorStream)>>;
}

pub(crate) type ConductorStream = Box<dyn ConductorIo>;

/// Deadlines span a whole exchange, including fragmented replies.
pub(crate) trait ConductorIo: protocol::Connection {
    fn peer_ip(&self) -> Option<std::net::IpAddr> {
        None
    }
    fn set_deadline(&mut self, deadline: Instant);
    /// Check for a complete reply without consuming any of its bytes.
    fn has_reply(&mut self, bytes: usize) -> io::Result<bool>;
}

#[cfg(test)]
impl ConductorIo for io::Cursor<Vec<u8>> {
    fn set_deadline(&mut self, _: Instant) {}
    fn has_reply(&mut self, _: usize) -> io::Result<bool> {
        Ok(true)
    }
}

#[cfg(all(test, unix))]
impl ConductorIo for std::os::unix::net::UnixStream {
    fn set_deadline(&mut self, _: Instant) {}
    fn has_reply(&mut self, _: usize) -> io::Result<bool> {
        Ok(true)
    }
}
