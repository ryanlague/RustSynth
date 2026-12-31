//! The radio can interrupt a real connection. Discovery and recovery belong to the figurine.
use figurine::network::{
    BandmateConnection, ConductorEndpoint, ConductorStream, Discovery, FigurineConnector, Stream,
};
use std::{
    io,
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

type Disconnect = dyn Fn() -> io::Result<()> + Send + Sync;

// Weak handles let the runtime release the listener or socket as soon as a session ends.
#[derive(Default)]
enum Link {
    Offline,
    #[default]
    Searching,
    Hosting(Weak<AtomicBool>),
    Joined(Weak<Disconnect>),
}

#[derive(Default)]
pub(super) struct Radio(Mutex<Link>);

impl Radio {
    pub fn set_offline(&self, offline: bool) {
        let mut link = self.0.lock().unwrap();
        if !offline {
            if matches!(*link, Link::Offline) {
                *link = Link::Searching;
            }
            return;
        }
        match std::mem::replace(&mut *link, Link::Offline) {
            Link::Hosting(host) => {
                if let Some(active) = host.upgrade() {
                    active.store(false, Relaxed);
                }
            }
            Link::Joined(callback) => {
                if let Some(disconnect) = callback.upgrade() {
                    let _ = disconnect();
                }
            }
            Link::Offline | Link::Searching => {}
        }
    }

    pub fn connected(&self) -> bool {
        match &*self.0.lock().unwrap() {
            Link::Hosting(host) => host.strong_count() > 0,
            Link::Joined(callback) => callback.strong_count() > 0,
            _ => false,
        }
    }

    pub fn hosting(&self) -> bool {
        matches!(&*self.0.lock().unwrap(), Link::Hosting(host) if host.strong_count() > 0)
    }

    fn online(&self) -> io::Result<MutexGuard<'_, Link>> {
        let link = self.0.lock().unwrap();
        if matches!(*link, Link::Offline) {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "Radio disabled",
            ));
        }
        Ok(link)
    }
}

pub(super) struct RadioConnector<C> {
    pub inner: C,
    pub radio: Arc<Radio>,
}

impl<C: FigurineConnector> FigurineConnector for RadioConnector<C> {
    fn discover(&self) -> io::Result<Discovery> {
        // Discovery can block. Let the panel cut power while a probe is in flight.
        *self.radio.online()? = Link::Searching;
        match self.inner.discover()? {
            Discovery::Host(endpoint, advertise) => {
                let active = Arc::new(AtomicBool::new(true));
                *self.radio.online()? = Link::Hosting(Arc::downgrade(&active));
                Ok(Discovery::Host(
                    endpoint,
                    Box::new(move || active.load(Relaxed) && advertise()),
                ))
            }
            Discovery::Join(mut connection) => {
                let disconnect: Arc<Disconnect> = Arc::from(connection.disconnect);
                *self.radio.online()? = Link::Joined(Arc::downgrade(&disconnect));
                connection.disconnect = Box::new(move || disconnect());
                Ok(Discovery::Join(connection))
            }
        }
    }

    fn listen_for_connections(&self) -> io::Result<ConductorEndpoint> {
        self.inner.listen_for_connections()
    }
    fn connect_local_player(&self) -> io::Result<(Stream, ConductorStream)> {
        self.inner.connect_local_player()
    }
    fn connect_to_conductor(&self) -> io::Result<BandmateConnection> {
        self.inner.connect_to_conductor()
    }
}
