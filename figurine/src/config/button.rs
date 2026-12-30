//! Button gestures shared by all input devices.
use std::time::Duration;

/// Maximum gap between consecutive taps.
pub const TAP_GAP: Duration = Duration::from_millis(300);
/// Start the visible countdown after this much continuous pressure.
pub const HOLD: Duration = Duration::from_millis(800);
/// Hold after a tap to claim leadership.
pub const CLAIM: Duration = Duration::from_secs(2);
/// Hold without a preceding tap to power off.
pub const POWER_OFF: Duration = Duration::from_secs(3);

const _: () = assert!(HOLD.as_millis() < CLAIM.as_millis());
const _: () = assert!(HOLD.as_millis() < POWER_OFF.as_millis());

/// Maximum wait between gesture deadline checks.
pub const POLL: Duration = Duration::from_millis(20);
/// Discard edges older than this to avoid replaying stale gestures.
pub const STALE: Duration = Duration::from_millis(500);
/// Maximum queued press and release edges for channel-backed buttons.
pub const EDGE_CAPACITY: usize = 32;
