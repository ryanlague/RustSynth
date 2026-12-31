//! Choose one discovery scope for every figurine in this simulator.
use figurine::network::TcpConnector;
use std::{
    io,
    net::{Ipv4Addr, SocketAddr, TcpListener, UdpSocket},
};

#[derive(Clone, Copy)]
pub enum Network {
    Isolated(SocketAddr),
    Existing,
}

impl Network {
    pub fn isolated() -> io::Result<Self> {
        // Choose a local port available for both UDP discovery and TCP sessions.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        UdpSocket::bind(address)?;
        Ok(Self::Isolated(address))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Isolated(_) => "Isolated",
            Self::Existing => "Existing LAN",
        }
    }

    pub fn connector(self) -> TcpConnector {
        match self {
            Self::Isolated(address) => TcpConnector::new(address),
            Self::Existing => TcpConnector::lan(),
        }
    }
}
