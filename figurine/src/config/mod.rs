//! Figurine defaults, session timing and resource limits.
//! NetworkManager settings live in network/linux_wifi/config.rs.
pub mod button;
pub mod discovery;
#[cfg(target_os = "linux")]
pub mod hardware;
pub mod ring;

use std::time::Duration;

/// Song used when automatic startup has no recovered session or explicit song.
pub const DEFAULT_SONG: &str = "clockwork_march";
/// Initial playback speed relative to the song's written tempo.
pub const DEFAULT_TEMPO_PERCENT: u8 = 100;

/// How often the conductor checks for connections and scheduled changes.
pub const POLL_INTERVAL: Duration = Duration::from_millis(10);
/// Probe idle players for disconnects and leave requests.
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);
/// Limit for connecting or completing an opening request.
pub const CONNECTION_TIMEOUT: Duration = Duration::from_secs(10);
/// Allow time for the conductor to sync clocks and transfer songs to peers.
pub const BANDMATE_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Bound the sockets and request buffers held for incomplete connections.
pub const MAX_PENDING_REQUESTS: usize = 16;

/// Use the shortest round trip from this many clock samples.
pub const CLOCK_PROBES: usize = 8;
const _: () = assert!(CLOCK_PROBES > 0, "Clock sync needs at least one sample");
/// Minimum lead time before a synchronized change, in microseconds.
pub const SCHEDULE_LEAD_US: u64 = 500_000;
/// Time for one revolution of the song skip indicator.
pub const SKIP_SWEEP: Duration = Duration::from_millis(600);
/// Grace period for a player to confirm a change, in microseconds.
pub const HANDOFF_TIMEOUT_US: u64 = 5_000_000;
/// Minimum time between audio driver error summaries.
pub const AUDIO_ERROR_INTERVAL: Duration = Duration::from_secs(5);

/// Total budget for a clock reply, confirmation or playback command.
pub const CONTROL_TIMEOUT: Duration = Duration::from_millis(250);
/// Allow slower devices to open their audio driver and prepare a song or part.
pub const PREPARE_TIMEOUT: Duration = Duration::from_secs(3);

/// Total time to receive end acknowledgements from all connected players.
pub const SESSION_END_TIMEOUT: Duration = Duration::from_secs(3);
/// Default retry window for a stranded hotspot bandmate, in seconds.
pub const RECOVERY_TIMEOUT_SECS: u64 = 120;
