//! Translate development terminal keys into controller commands.
use super::{ExitCallback, InputSource};
use controller::Controller;
use nix::sys::termios::{self, LocalFlags, SetArg, SpecialCharacterIndices, Termios};
use std::{
    io::{self, IsTerminal, Read},
    thread,
};

#[derive(Default)]
pub(crate) struct TerminalInput {
    original_mode: Option<Termios>,
}

impl InputSource for TerminalInput {
    fn start(&mut self, controller: Controller, exit: ExitCallback) -> io::Result<()> {
        let stdin = io::stdin();
        if !stdin.is_terminal() {
            return Err(io::Error::other(
                "Terminal input requires a terminal on stdin",
            ));
        }

        let original = termios::tcgetattr(&stdin)?;
        let mut mode = original.clone();
        // Read individual keys while keeping signals and normal log output enabled.
        mode.local_flags
            .remove(LocalFlags::ICANON | LocalFlags::ECHO);
        mode.control_chars[SpecialCharacterIndices::VMIN as usize] = 1;
        mode.control_chars[SpecialCharacterIndices::VTIME as usize] = 0;
        termios::tcsetattr(&stdin, SetArg::TCSANOW, &mode)?;
        self.original_mode = Some(original);

        thread::Builder::new()
            .name("terminal-buttons".into())
            .spawn(move || read_buttons(stdin, controller, exit))?;
        log::info!("Space play/pause | S stop | N next | P previous | Q exit");
        Ok(())
    }
}

fn read_buttons(mut input: impl Read, controller: Controller, exit: ExitCallback) {
    let mut key = [0];
    while input.read_exact(&mut key).is_ok() {
        let result = match key[0].to_ascii_lowercase() {
            b' ' => controller.toggle(),
            b's' => controller.stop(),
            b'n' => controller.next_song(),
            b'p' => controller.previous_song(),
            b'q' => return exit(),
            _ => continue,
        };
        if let Err(error) = result {
            log::warn!("Button command failed: {error}");
        }
    }
}

impl Drop for TerminalInput {
    fn drop(&mut self) {
        if let Some(original) = &self.original_mode
            && let Err(error) = termios::tcsetattr(io::stdin(), SetArg::TCSAFLUSH, original)
        {
            log::warn!("Could not restore terminal settings: {error}");
        }
    }
}
