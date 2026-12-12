//! Connections carry an ordered, reliable byte stream. Only the adapter knows
//! how to establish a connection or interrupt a blocked read on its hardware.
mod tcp;
#[cfg(test)]
mod tests;
pub(crate) use tcp::TcpConnector;

use controller::Controller;
use std::io;

pub(crate) type Stream = Box<dyn protocol::Connection>;
pub(crate) type DisconnectCallback = Box<dyn Fn() -> io::Result<()> + Send + Sync>;

pub(crate) trait FigurineConnector {
    fn connect_to_conductor(&self) -> io::Result<BandmateConnection>;
    fn listen_for_connections(&self) -> io::Result<ConductorEndpoint>;
    fn connect_local_player(&self) -> io::Result<(Stream, Stream)>;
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
    fn try_accept(&self) -> io::Result<Option<Stream>>;
}
