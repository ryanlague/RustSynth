//! Device startup and cleanup shared by both session roles.
mod bandmate;
mod host;
mod shutdown;

use crate::{
    input::{ExitCallback, InputSource},
    network::{FigurineConnector, NetworkProvider},
    status::{Reporting, StatusReporter},
};
use controller::Controller;
use engine::character::Character;
use shutdown::Shutdown;
use std::{error::Error, sync::Arc, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The session role is separate from the figurine's character and controls.
pub enum Role {
    Conductor { song: String },
    Bandmate { schedule: protocol::Schedule },
}

pub struct Figurine {
    character: Character,
    network_provider: Box<dyn NetworkProvider>,
    connector: Box<dyn FigurineConnector>,
    input: Box<dyn InputSource>,
    input_started: bool,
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
            network_provider,
            connector,
            input,
            input_started: false,
            reporter: None,
            devices: crate::player::Devices::default(),
            recovery_timeout: Duration::from_secs(crate::config::RECOVERY_TIMEOUT_SECS),
            shutdown: Arc::default(),
        }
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

    pub fn run(mut self, role: Role) -> Result<()> {
        let reporting = self.reporter.take().map(Reporting::start).transpose()?;
        if let Some(output) = &reporting {
            self.devices.status = output.feed.clone();
            self.input
                .set_button_feedback(output.feed.button_feedback());
        }
        let result = match role {
            Role::Conductor { song } => self.host(&song),
            Role::Bandmate { schedule } => self.join(schedule),
        };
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

    fn start_input(&mut self, controller: Controller) -> std::io::Result<()> {
        // Reconnecting replaces the socket, but the control address stays fixed.
        if !self.input_started {
            self.input.start(controller, self.exit_callback())?;
            self.input_started = true;
        }
        Ok(())
    }
}
