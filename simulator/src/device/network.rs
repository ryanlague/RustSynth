//! One private discovery domain per simulator. Audio and controls use real loopback TCP.
use super::Panel;
use figurine::network::{
    BandmateConnection, ConductorEndpoint, ConductorStream, Discovery, FigurineConnector, Stream,
    TcpConnector,
};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, Weak, atomic::Ordering::Relaxed},
};

struct Host {
    id: u64,
    address: SocketAddr,
}
#[derive(Clone, Default)]
pub struct Airspace(Arc<Mutex<Weak<Host>>>);
impl Airspace {
    pub fn current(&self) -> Option<(u64, SocketAddr)> {
        self.0
            .lock()
            .unwrap()
            .upgrade()
            .map(|host| (host.id, host.address))
    }
}

pub(super) struct Connector {
    pub id: u64,
    pub air: Airspace,
    pub panel: Arc<Panel>,
}
impl Connector {
    fn check_link(&self) -> io::Result<()> {
        if self.panel.offline.load(Relaxed) {
            Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "Radio disabled",
            ))
        } else {
            Ok(())
        }
    }
}

impl FigurineConnector for Connector {
    fn discover(&self) -> io::Result<Discovery> {
        self.check_link()?;
        let mut current = self.air.0.lock().unwrap();
        if current.upgrade().is_some() {
            drop(current);
            return self.connect_to_conductor().map(Discovery::Join);
        }
        let (address, endpoint) = TcpConnector::bind((Ipv4Addr::LOCALHOST, 0).into())?;
        let host = Arc::new(Host {
            id: self.id,
            address,
        });
        *current = Arc::downgrade(&host);
        let panel = self.panel.clone();
        Ok(Discovery::Host(
            endpoint,
            Box::new(move || {
                let _lease = &host;
                !panel.offline.load(Relaxed)
            }),
        ))
    }
    fn listen_for_connections(&self) -> io::Result<ConductorEndpoint> {
        Err(io::Error::other("Use automatic discovery"))
    }
    fn connect_local_player(&self) -> io::Result<(Stream, ConductorStream)> {
        TcpConnector::new((Ipv4Addr::LOCALHOST, 0).into()).connect_local_player()
    }
    fn connect_to_conductor(&self) -> io::Result<BandmateConnection> {
        let (_, address) = self.air.current().ok_or(io::ErrorKind::NotConnected)?;
        let mut socket = TcpConnector::new(address).connect_to_conductor()?;
        let mut link = self.panel.disconnect.lock().unwrap();
        self.check_link()?;
        let disconnect: Arc<dyn Fn() -> io::Result<()> + Send + Sync> =
            Arc::from(socket.disconnect);
        let copy = disconnect.clone();
        *link = Some(Box::new(move || copy()));
        socket.disconnect = Box::new(move || disconnect());
        Ok(socket)
    }
}
