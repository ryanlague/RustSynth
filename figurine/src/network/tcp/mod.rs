//! Connect local and remote players and controllers over TCP.
mod discovery;
mod exchange;
mod listener;
use super::{BandmateConnection, ConductorEndpoint, ConductorStream, FigurineConnector, Stream};
use controller::Controller;
use listener::TcpSessionListener;
use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
};

use crate::config::{BANDMATE_IDLE_TIMEOUT, CONNECTION_TIMEOUT};

pub struct TcpConnector {
    address: SocketAddr,
}

impl TcpConnector {
    pub fn bind(address: SocketAddr) -> io::Result<(SocketAddr, ConductorEndpoint)> {
        let listener = TcpSessionListener::bind(address)?;
        Ok((
            listener.address,
            ConductorEndpoint {
                controller: Controller::new(local_destination(listener.address)),
                listener: Box::new(listener),
            },
        ))
    }

    pub fn new(address: SocketAddr) -> Self {
        Self { address }
    }
}

impl FigurineConnector for TcpConnector {
    fn discover(&self) -> io::Result<super::Discovery> {
        discovery::discover(self.address)
    }
    fn connect_to_conductor(&self) -> io::Result<BandmateConnection> {
        let stream = open_player_stream(self.address).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Cannot connect to conductor at {}: {error}", self.address),
            )
        })?;
        stream.set_read_timeout(Some(BANDMATE_IDLE_TIMEOUT))?;
        stream.set_write_timeout(Some(CONNECTION_TIMEOUT))?;
        let socket = stream.try_clone()?;
        Ok(BandmateConnection {
            stream: Box::new(stream),
            disconnect: Box::new(move || socket.shutdown(Shutdown::Both)),
            controller: Controller::new(self.address),
        })
    }

    fn listen_for_connections(&self) -> io::Result<ConductorEndpoint> {
        Ok(Self::bind(self.address)?.1)
    }

    fn connect_local_player(&self) -> io::Result<(Stream, ConductorStream)> {
        let local = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let player_stream = open_player_stream(local.local_addr()?)?;
        let (conductor_stream, _) = local.accept()?;
        Ok((
            Box::new(player_stream),
            configure_conductor_stream(conductor_stream)?,
        ))
    }
}

fn poll_again(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

fn open_player_stream(address: SocketAddr) -> io::Result<TcpStream> {
    let stream = TcpStream::connect_timeout(&address, CONNECTION_TIMEOUT)?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

fn configure_conductor_stream(stream: TcpStream) -> io::Result<ConductorStream> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    Ok(Box::new(exchange::Exchange::new(stream)))
}

// A wildcard listen address needs a concrete destination for local buttons.
fn local_destination(mut address: SocketAddr) -> SocketAddr {
    if address.ip().is_unspecified() {
        address.set_ip(if address.is_ipv4() {
            Ipv4Addr::LOCALHOST.into()
        } else {
            Ipv6Addr::LOCALHOST.into()
        });
    }
    address
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_controls_keep_the_bound_port() {
        for (bind, expected) in [
            ("0.0.0.0:8123", "127.0.0.1:8123"),
            ("[::]:8123", "[::1]:8123"),
            ("192.168.1.8:8123", "192.168.1.8:8123"),
        ] {
            assert_eq!(
                local_destination(bind.parse().unwrap()).to_string(),
                expected
            );
        }
    }
}
