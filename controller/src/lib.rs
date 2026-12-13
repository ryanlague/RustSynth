//! One request per connection. The conductor owns playback state.
pub use protocol::{Schedule, catalog::Category};
use protocol::{song_change, transport::Action};
use std::{
    error::Error,
    io,
    net::{SocketAddr, TcpStream},
    sync::Arc,
    time::Duration,
};

pub const DEFAULT_CONDUCTOR: &str = "127.0.0.1:9000";

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone)]
pub struct Controller {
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
            connect: Arc::new(connect),
            schedule: None,
        }
    }

    /// Return a controller with a timing override, leaving the original unchanged.
    pub fn at(&self, schedule: Schedule) -> Self {
        Self {
            connect: self.connect.clone(),
            schedule: Some(schedule),
        }
    }

    pub fn set_handoff_policy(&self, policy: Schedule) -> Result<()> {
        let mut stream = (self.connect)()?;
        Action::SetHandoffPolicy(policy).request(&mut stream)
    }

    fn send(&self, action: Action) -> Result<()> {
        let mut stream = (self.connect)()?;
        action.request_at(
            &mut stream,
            self.schedule.unwrap_or_else(|| action.default_schedule()),
        )
    }

    pub fn list(&self, category: Category) -> Result<Vec<String>> {
        let mut stream = (self.connect)()?;
        category.request(&mut stream)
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
        self.send(Action::Tempo(protocol::transport::TempoPercent::new(
            percent,
        )?))
    }

    pub fn change_song(&self, name: &str) -> Result<()> {
        let mut stream = (self.connect)()?;
        song_change::request_at(
            &mut stream,
            name,
            self.schedule.unwrap_or(Schedule::DEFAULT_SONG_CHANGE),
        )
    }
}
