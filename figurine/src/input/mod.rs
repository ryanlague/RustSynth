//! Local controls send commands through the same controller as the remote CLI.
#[cfg(any(target_os = "linux", test))]
mod button;
#[cfg(target_os = "linux")]
pub(crate) use button::ButtonInput;

#[cfg(unix)]
mod terminal;
#[cfg(unix)]
pub(crate) use terminal::TerminalInput;

use controller::Controller;
use std::{io, sync::Arc};

pub(crate) type ExitCallback = Arc<dyn Fn() + Send + Sync>;

/// A device owns its input source for the session. Implementations keep any
/// resources they need and release them on drop.
pub(crate) trait InputSource {
    fn start(&mut self, controller: Controller, exit: ExitCallback) -> io::Result<()>;
}

/// Network commands arrive through the conductor's listener in every mode.
pub(crate) struct RemoteOnly;

impl InputSource for RemoteOnly {
    fn start(&mut self, _controller: Controller, _exit: ExitCallback) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(not(unix))]
#[derive(Default)]
pub(crate) struct TerminalInput;

#[cfg(not(unix))]
impl InputSource for TerminalInput {
    fn start(&mut self, _controller: Controller, _exit: ExitCallback) -> io::Result<()> {
        Err(io::Error::other("Terminal input requires Unix"))
    }
}
