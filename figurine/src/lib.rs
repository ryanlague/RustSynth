//! Shared figurine runtime and hardware interfaces.
mod conductor;
mod config;
pub mod input;
pub mod installation;
pub mod network;
pub mod output;
mod player;
pub mod preferences;
mod runtime;
pub mod settings;
pub mod status;
pub mod volume;
pub use runtime::{Figurine, Role};

pub use config::{DEFAULT_SONG, RECOVERY_TIMEOUT_SECS};

/// Resolve the song to play if this character starts a band.
pub fn initial_song(
    character: engine::character::Character,
    song: Option<String>,
    unrestricted: bool,
) -> Result<String, String> {
    if unrestricted {
        return Ok(song.unwrap_or_else(|| DEFAULT_SONG.into()));
    }
    match song {
        Some(name) => {
            character.require_song(&name)?;
            Ok(name)
        }
        None => character.first_song(),
    }
}
