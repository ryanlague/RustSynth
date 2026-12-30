//! Drop a real TCP connection on link loss, then let the figurine retry.
use super::Panel;
use figurine::network::{
    BandmateConnection, ConductorEndpoint, ConductorStream, FigurineConnector, NetworkProvider,
    Stream, TcpConnector,
};
use std::{
    io,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Duration,
};

pub(super) struct Radio(pub(super) Arc<Panel>);
impl NetworkProvider for Radio {
    fn retry_delay(&self) -> Option<Duration> {
        Some(Duration::from_millis(350))
    }
    fn init_network(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn join_network(&mut self) -> io::Result<()> {
        self.0.check_link()
    }
    fn disconnect(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Panel {
    pub(super) fn check_link(&self) -> io::Result<()> {
        if self.offline.load(Relaxed) {
            Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "Simulated link down",
            ))
        } else {
            Ok(())
        }
    }
}

pub(super) struct Connector {
    pub(super) tcp: TcpConnector,
    pub(super) panel: Arc<Panel>,
    pub(super) endpoint: std::cell::RefCell<Option<ConductorEndpoint>>,
}
impl FigurineConnector for Connector {
    fn listen_for_connections(&self) -> io::Result<ConductorEndpoint> {
        self.endpoint
            .take()
            .ok_or_else(|| io::Error::other("No conductor listener"))
    }
    fn connect_local_player(&self) -> io::Result<(Stream, ConductorStream)> {
        self.tcp.connect_local_player()
    }
    fn connect_to_conductor(&self) -> io::Result<BandmateConnection> {
        let mut socket = self.tcp.connect_to_conductor()?;
        let mut link = self.panel.disconnect.lock().unwrap();
        self.panel.check_link()?;
        let disconnect: Arc<dyn Fn() -> io::Result<()> + Send + Sync> =
            Arc::from(socket.disconnect);
        let copy = disconnect.clone();
        *link = Some(Box::new(move || copy()));
        socket.disconnect = Box::new(move || disconnect());
        Ok(socket)
    }
}
