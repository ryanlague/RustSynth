//! Local controls send commands through the same controller as the remote CLI.
mod button;
pub use button::Edge;
#[cfg(target_os = "linux")]
pub use button::check_button;

pub use button::{Button, ButtonInput, ButtonSender};

#[cfg(unix)]
mod terminal;
#[cfg(unix)]
pub use terminal::TerminalInput;

use controller::Controller;
use std::{io, sync::Arc};

pub enum ButtonEvent {
    Pressed,
    DisconnectedTap,
    /// Number of taps in a command accepted by the conductor.
    AcceptedTaps(u8),
    Released,
    Hold(u8),
    Claim(u8),
    PowerOff,
}

pub type ButtonFeedback = Arc<dyn Fn(ButtonEvent) + Send + Sync>;
pub type ExitCallback = Arc<dyn Fn() + Send + Sync>;

/// A device owns its input source for the session. Implementations keep any
/// resources they need and release them on drop.
pub trait InputSource {
    /// Local feedback is independent of the result of a band command.
    fn set_button_feedback(&mut self, _feedback: ButtonFeedback) {}

    fn start(&mut self, controller: Controller, exit: ExitCallback) -> io::Result<()>;
}

/// Network commands arrive through the conductor's listener in every mode.
pub struct RemoteOnly;

impl InputSource for RemoteOnly {
    fn start(&mut self, _controller: Controller, _exit: ExitCallback) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(not(unix))]
#[derive(Default)]
pub struct TerminalInput;

#[cfg(not(unix))]
impl InputSource for TerminalInput {
    fn start(&mut self, _controller: Controller, _exit: ExitCallback) -> io::Result<()> {
        Err(io::Error::other("Terminal input requires Unix"))
    }
}
