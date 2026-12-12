use super::{BandmateConnection, ConductorEndpoint, FigurineConnector, Listener, Stream};
use controller::Controller;
use std::{
    fmt, io,
    net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    time::Duration,
};

pub(crate) struct TcpConnector {
    address: SocketAddr,
}

impl TcpConnector {
    pub(crate) fn new(address: SocketAddr) -> Self {
        Self { address }
    }
}

impl FigurineConnector for TcpConnector {
    fn connect_to_conductor(&self) -> io::Result<BandmateConnection> {
        let stream = open_player_stream(self.address)?;
        let socket = stream.try_clone()?;
        Ok(BandmateConnection {
            stream: Box::new(stream),
            disconnect: Box::new(move || socket.shutdown(Shutdown::Both)),
            controller: Controller::new(self.address),
        })
    }

    fn listen_for_connections(&self) -> io::Result<ConductorEndpoint> {
        let listener = TcpListener::bind(self.address)?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        Ok(ConductorEndpoint {
            listener: Box::new(TcpSessionListener { listener, address }),
            controller: Controller::new(local_destination(address)),
        })
    }

    fn connect_local_player(&self) -> io::Result<(Stream, Stream)> {
        let local = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let player_stream = open_player_stream(local.local_addr()?)?;
        let (conductor_stream, _) = local.accept()?;
        Ok((
            Box::new(player_stream),
            configure_conductor_stream(conductor_stream)?,
        ))
    }
}

fn open_player_stream(address: SocketAddr) -> io::Result<TcpStream> {
    let stream = TcpStream::connect(address)?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

fn configure_conductor_stream(stream: TcpStream) -> io::Result<Stream> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    let timeout = Some(Duration::from_secs(10));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    Ok(Box::new(stream))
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

struct TcpSessionListener {
    listener: TcpListener,
    address: SocketAddr,
}

impl fmt::Display for TcpSessionListener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.address.fmt(f)
    }
}

impl Listener for TcpSessionListener {
    fn try_accept(&self) -> io::Result<Option<Stream>> {
        match self.listener.accept() {
            Ok((stream, _)) => configure_conductor_stream(stream).map(Some),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }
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
