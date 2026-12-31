//! One request per connection. The conductor owns playback state.
pub use protocol::{Schedule, catalog::Category, volume::Level};
use protocol::{
    song_change,
    transport::{Action, TempoPercent},
};
use std::{
    error::Error,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream},
    sync::Arc,
    time::Duration,
};

pub const DEFAULT_CONDUCTOR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 9000);

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// Retarget a physical control surface when its player reconnects.
#[derive(Clone, Default)]
pub struct LocalControls(Arc<std::sync::Mutex<Option<(u8, Controller)>>>);

impl LocalControls {
    pub fn attach(&self, id: u8, controller: Controller) {
        *self.0.lock().unwrap() = Some((id, controller));
    }
    pub fn detach(&self) {
        self.0.lock().unwrap().take();
    }
    fn target(&self) -> io::Result<(u8, Controller)> {
        self.0
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "Waiting for a band"))
    }
    pub fn controller(&self) -> Controller {
        let source = self.clone();
        let mut controller = Controller::with_connector(move || (source.target()?.1.connect)());
        controller.local = Some(self.clone());
        controller
    }
}

#[derive(Clone)]
pub struct Controller {
    local: Option<LocalControls>,
    schedule: Option<Schedule>,
    connect: Arc<dyn Fn() -> io::Result<Box<dyn protocol::Connection>> + Send + Sync>,
}

impl Controller {
    /// Use TCP for a command-line controller or a TCP-connected figurine.
    pub fn new(address: SocketAddr) -> Self {
        Self::with_connector(move || {
            let timeout = Duration::from_secs(15);
            let stream = TcpStream::connect_timeout(&address, timeout)?;
            stream.set_read_timeout(Some(timeout))?;
            stream.set_write_timeout(Some(timeout))?;
            Ok(Box::new(stream))
        })
    }

    /// Open a fresh connection for each command, using the device's transport.
    pub fn with_connector(
        connect: impl Fn() -> io::Result<Box<dyn protocol::Connection>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            local: None,
            connect: Arc::new(connect),
            schedule: None,
        }
    }

    /// Return a controller with a timing override. Pass None to restore command defaults.
    pub fn at(&self, schedule: impl Into<Option<Schedule>>) -> Self {
        Self {
            local: self.local.clone(),
            connect: self.connect.clone(),
            schedule: schedule.into(),
        }
    }

    fn send(&self, action: Action) -> Result<()> {
        let mut stream = (self.connect)()?;
        match self.schedule {
            Some(schedule) => action.request_at(&mut stream, schedule),
            None => action.request(&mut stream),
        }
    }

    pub fn list(&self, category: Category) -> Result<Vec<String>> {
        let mut stream = (self.connect)()?;
        category.request(&mut stream)
    }

    pub fn version(&self, all: bool) -> Result<String> {
        protocol::session::version(&mut (self.connect)()?, all)
    }

    pub fn status(&self) -> Result<String> {
        protocol::session::status(&mut (self.connect)()?)
    }

    pub fn end_session(&self) -> Result<()> {
        protocol::session::end_session(&mut (self.connect)()?)
    }

    pub fn remove_player(&self, id: u8) -> Result<()> {
        protocol::session::remove_player(&mut (self.connect)()?, id)
    }

    pub fn transfer_leadership(&self, id: u8) -> Result<()> {
        self.send(Action::TransferLeadership(id))
    }

    fn local_player(&self) -> Result<(u8, Controller)> {
        Ok(self
            .local
            .as_ref()
            .ok_or("Missing local player")?
            .target()?)
    }

    pub fn claim_leadership(&self) -> Result<()> {
        let (id, controller) = self.local_player()?;
        controller.transfer_leadership(id)
    }

    pub fn volume(&self, percent: u8) -> Result<()> {
        protocol::volume::Change::Master(Level::new(percent)?).request(&mut (self.connect)()?)
    }

    pub fn volume_limit(&self, percent: u8) -> Result<()> {
        protocol::volume::Change::Limit(Level::new(percent)?).request(&mut (self.connect)()?)
    }

    pub fn player_volume(&self, id: u8, percent: u8) -> Result<()> {
        if id == 0 {
            return Err("Invalid player ID".into());
        }
        protocol::volume::Change::Player(id, Level::new(percent)?).request(&mut (self.connect)()?)
    }

    pub fn own_volume(&self, percent: u8) -> Result<()> {
        let (id, controller) = self.local_player()?;
        controller.player_volume(id, percent)
    }

    pub fn play(&self) -> Result<()> {
        self.send(Action::Play)
    }
    pub fn pause(&self) -> Result<()> {
        self.send(Action::Pause)
    }
    pub fn stop(&self) -> Result<()> {
        self.send(Action::Stop)
    }
    pub fn toggle(&self) -> Result<()> {
        self.send(Action::Toggle)
    }
    pub fn next_song(&self) -> Result<()> {
        self.send(Action::NextSong)
    }
    pub fn previous_song(&self) -> Result<()> {
        self.send(Action::PreviousSong)
    }
    pub fn tempo(&self, percent: u8) -> Result<()> {
        self.send(Action::Tempo(TempoPercent::new(percent)?))
    }

    pub fn change_song(&self, name: &str) -> Result<()> {
        let mut stream = (self.connect)()?;
        match self.schedule {
            Some(schedule) => song_change::request_at(&mut stream, name, schedule),
            None => song_change::request(&mut stream, name),
        }
    }
}
