//! Raspberry Pi wiring and bench limits.
use std::time::Duration;

/// Kernel filter for bouncing switch contacts.
pub const DEBOUNCE: Duration = Duration::from_millis(25);
