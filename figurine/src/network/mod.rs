//! Connections carry an ordered, reliable byte stream. Only the adapter knows
//! how to establish a connection or interrupt a blocked read on its hardware.
mod linux_wifi;
mod pairing;
mod provider;
mod tcp;

pub use linux_wifi::HOTSPOT_IP;
use linux_wifi::LinuxWifi;
pub(crate) use pairing::StoredPairing;
pub use provider::{ExistingNetwork, NetworkProvider};
pub use tcp::TcpConnector;

#[cfg(test)]
mod tests;

use controller::Controller;
use std::{io, time::Instant};

pub type Stream = Box<dyn protocol::Connection>;
pub type DisconnectCallback = Box<dyn Fn() -> io::Result<()> + Send + Sync>;

/// A host keeps its advertisement alive for the lifetime of its listener.
pub enum Discovery {
    Join(BandmateConnection),
    Host(ConductorEndpoint, Box<dyn Fn() -> bool>),
}
pub trait FigurineConnector {
    fn discover(&self) -> io::Result<Discovery> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Discovery unavailable on this transport",
        ))
    }
    fn connect_to_conductor(&self) -> io::Result<BandmateConnection>;
    fn listen_for_connections(&self) -> io::Result<ConductorEndpoint>;
    fn connect_local_player(&self) -> io::Result<(Stream, ConductorStream)>;
}

pub struct BandmateConnection {
    pub stream: Stream,
    pub disconnect: DisconnectCallback,
    pub controller: Controller,
}

pub struct ConductorEndpoint {
    pub listener: Box<dyn Listener>,
    pub controller: Controller,
}

pub trait Listener: std::fmt::Display + Send {
    /// Return immediately with None when no player or controller is waiting.
    fn try_accept(&mut self) -> io::Result<Option<(protocol::Request, ConductorStream)>>;
}

pub type ConductorStream = Box<dyn ConductorIo>;

/// Deadlines span a whole exchange, including fragmented replies.
pub trait ConductorIo: protocol::Connection {
    fn peer_ip(&self) -> Option<std::net::IpAddr> {
        None
    }
    fn set_deadline(&mut self, deadline: Instant);
    /// Check for a complete reply without consuming any of its bytes.
    fn has_reply(&mut self, bytes: usize) -> io::Result<bool>;
}

pub fn hotspot() -> std::io::Result<Box<dyn NetworkProvider>> {
    Ok(Box::new(LinuxWifi::new(Box::new(StoredPairing))?))
}
