//! Device startup and cleanup shared by both session roles.
mod automatic;
mod bandmate;
mod host;
mod shutdown;

use crate::{
    input::{ExitCallback, InputSource},
    network::{FigurineConnector, NetworkProvider},
    status::{Reporting, StatusReporter},
};
use engine::character::Character;
use shutdown::Shutdown;
use std::{error::Error, sync::Arc, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The session role is separate from the figurine's character and controls.
pub enum Role {
    Auto { song: Option<String> },
    Conductor { song: String },
    Bandmate { schedule: protocol::Schedule },
}

pub struct Figurine {
    character: Character,
    unrestricted: bool,
    network_provider: Box<dyn NetworkProvider>,
    connector: Box<dyn FigurineConnector>,
    input: Box<dyn InputSource>,
    controls: controller::LocalControls,
    reporter: Option<Box<dyn StatusReporter>>,
    devices: crate::player::Devices,
    recovery_timeout: Duration,
    shutdown: Arc<Shutdown>,
}

impl Figurine {
    pub fn new(
        character: Character,
        network_provider: Box<dyn NetworkProvider>,
        connector: Box<dyn FigurineConnector>,
        input: Box<dyn InputSource>,
    ) -> Self {
        Self {
            character,
            unrestricted: false,
            network_provider,
            connector,
            input,
            controls: Default::default(),
            reporter: None,
            devices: crate::player::Devices::default(),
            recovery_timeout: Duration::from_secs(crate::config::RECOVERY_TIMEOUT_SECS),
            shutdown: Arc::default(),
        }
    }

    pub fn with_unrestricted(mut self, unrestricted: bool) -> Self {
        self.unrestricted = unrestricted;
        self
    }

    pub fn with_volume(mut self, volume: crate::volume::Volume) -> Self {
        self.devices.volume = volume;
        self
    }

    pub fn with_audio(mut self, open: crate::output::OpenOutput) -> Self {
        self.devices.audio = open;
        self
    }

    pub fn with_observer(mut self, observer: Arc<dyn crate::status::SessionObserver>) -> Self {
        self.devices.observer = Some(observer);
        self
    }

    pub fn with_reporter(mut self, reporter: Box<dyn StatusReporter>) -> Self {
        self.reporter = Some(reporter);
        self
    }

    pub fn with_recovery_timeout(mut self, timeout: Duration) -> Self {
        self.recovery_timeout = timeout;
        self
    }

    /// A control surface that follows this player across changes of host.
    pub fn controller(&self) -> controller::Controller {
        self.controls.controller()
    }

    pub fn run(mut self, role: Role) -> Result<()> {
        if self.shutdown.requested() {
            return Ok(());
        }
        if !self.unrestricted && !matches!(role, Role::Bandmate { .. }) {
            engine::storage::characters::validate_ownership()?;
            if let Role::Auto { song: Some(song) } | Role::Conductor { song } = &role {
                self.character.require_song(song)?;
            }
        }
        let reporting = self.reporter.take().map(Reporting::start).transpose()?;
        if let Some(output) = &reporting {
            self.devices.status = output.feed.clone();
            self.input
                .set_button_feedback(output.feed.button_feedback());
        }
        // The power gesture must work while networking is still unavailable.
        self.input.start(self.controller(), self.exit_callback())?;
        let result = match role {
            Role::Auto { song } => self.automatic(song),
            Role::Conductor { song } => self.host(&song),
            Role::Bandmate { schedule } => self.join(schedule),
        };
        self.controls.detach();
        // Release GPIO and finish any in-flight button command before restoring Wi-Fi.
        drop(self.input);
        drop(reporting);
        let disconnect = self.network_provider.disconnect();
        if let Err(error) = result {
            if let Err(cleanup_error) = disconnect {
                log::warn!("Network cleanup failed: {cleanup_error}");
            }
            return Err(error);
        }
        disconnect?;
        Ok(())
    }

    pub fn exit_callback(&self) -> ExitCallback {
        self.shutdown.exit_callback()
    }
}
