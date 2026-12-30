//! Wi-Fi defaults and validation before touching a device.
use engine::config::APP_NAME;
use std::{
    env,
    io::{Error, ErrorKind, Result},
    net::Ipv4Addr,
    time::Duration,
};

/// The AP's IPv4 address is also the TCP destination for every bandmate.
pub const HOTSPOT_IP: Ipv4Addr = Ipv4Addr::new(192, 168, 50, 1);
/// IPv4 prefix length for the conductor's shared network.
pub(super) const HOTSPOT_PREFIX: u8 = 24;
/// Delay before retrying hotspot activation.
pub(super) const RETRY: Duration = Duration::from_secs(3);
/// Time between watchdog checks.
pub(super) const CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// Maximum wait passed to nmcli in seconds.
pub(super) const NMCLI_WAIT_SECS: &str = "15";
/// Failed activations before giving up.
pub(super) const MAX_ACTIVATION_FAILURES: u8 = 3;
/// Wi-Fi interface used unless overridden.
const DEFAULT_INTERFACE: &str = "wlan0";

pub(super) fn interface() -> Result<String> {
    if !cfg!(target_os = "linux") {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "Hotspot mode requires Linux with NetworkManager. Use --network existing on this platform.",
        ));
    }
    let interface =
        env::var(APP_NAME.env_var("WIFI_INTERFACE")).unwrap_or_else(|_| DEFAULT_INTERFACE.into());
    if interface.is_empty() {
        return Err(Error::other("Provide a Wi-Fi interface"));
    }
    Ok(interface)
}
