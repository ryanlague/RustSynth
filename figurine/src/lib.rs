//! Shared figurine runtime and hardware interfaces.
mod conductor;
mod config;
pub mod input;
pub mod network;
pub mod output;
mod player;
mod runtime;
pub mod status;
pub use runtime::{Figurine, Role};

pub use config::{DEFAULT_SONG, RECOVERY_TIMEOUT_SECS};
