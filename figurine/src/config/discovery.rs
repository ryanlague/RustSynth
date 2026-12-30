//! Finding a conductor and retrying after a lost session.
use std::time::Duration;

/// Discovery rounds before trying to host a band.
pub const PROBE_ROUNDS: usize = 3;
/// Minimum wait per probe before adding device-specific jitter.
pub const PROBE_INTERVAL: Duration = Duration::from_millis(150);
/// Time between conductor announcements.
pub const BEACON_INTERVAL: Duration = Duration::from_secs(2);
/// Maximum datagrams processed in one poll.
pub const MAX_PACKETS_PER_POLL: usize = 16;
/// Delay before restarting discovery after a transient failure.
pub const RETRY_INTERVAL: Duration = Duration::from_millis(150);
