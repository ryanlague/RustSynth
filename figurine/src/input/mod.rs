//! Local controls send commands through the same controller as the remote CLI.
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
    fn start(&mut self, _controller: Controller, exit: ExitCallback) -> io::Result<()> {
        listen_for_shutdown(exit)
    }
}

#[cfg(not(unix))]
#[derive(Default)]
pub(crate) struct TerminalInput;

#[cfg(not(unix))]
impl InputSource for TerminalInput {
    fn start(&mut self, _controller: Controller, _exit: ExitCallback) -> io::Result<()> {
        Err(io::Error::other("--dev requires a Unix terminal"))
    }
}

fn listen_for_shutdown(exit: ExitCallback) -> io::Result<()> {
    ctrlc::set_handler(move || exit()).map_err(io::Error::other)
}
