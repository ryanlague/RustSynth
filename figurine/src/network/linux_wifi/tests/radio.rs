//! Simulate NetworkManager commands and changes in radio state.
use super::*;
use std::sync::Mutex;

#[derive(Default)]
pub(super) struct Radio {
    pub(super) active: String,
    pub(super) device_state: Option<&'static str>,
    pub(super) commands: Vec<Vec<String>>,
    pub(super) fail_activation: bool,
    pub(super) fail_add: bool,
    pub(super) fail_delete: bool,
    pub(super) fail_restore: bool,
    pub(super) missing: bool,
    pub(super) switch_during_scan: Option<String>,
}

pub(super) fn simulated(active: &str) -> (LinuxWifi, Arc<Mutex<Radio>>) {
    let state = Arc::new(Mutex::new(Radio {
        active: active.into(),
        ..Default::default()
    }));
    let radio = state.clone();
    let profile = Profile {
        interface: "wlan1".into(),
        credentials: WifiCredentials::new("My Band".into(), "test secret").unwrap(),
        uuid: "ours".into(),
        run: Box::new(move |args, password| {
            assert!(!args.iter().any(|arg| arg.contains("test secret")));
            assert_eq!(
                password,
                args.contains(&"passwd-file").then_some("test secret")
            );
            let mut radio = radio.lock().unwrap();
            radio
                .commands
                .push(args.iter().map(|s| s.to_string()).collect());
            match args {
                [
                    "--escape",
                    "no",
                    "-g",
                    "SSID",
                    "device",
                    "wifi",
                    "list",
                    "ifname",
                    "wlan1",
                    "--rescan",
                    "yes",
                ] => {
                    if let Some(active) = radio.switch_during_scan.take() {
                        radio.active = active;
                    }
                    return Ok(if radio.missing {
                        "My Band 2"
                    } else {
                        "Home\nMy Band"
                    }
                    .into());
                }
                ["-g", "GENERAL.STATE", "device", "show", "wlan1"] => {
                    return Ok(radio.device_state.unwrap_or("100 (connected)").into());
                }
                ["-g", "GENERAL.CON-UUID", "device", "show", "wlan1"] => {
                    return Ok(radio.active.clone());
                }
                ["connection", "add", "save", "no", ..] => {
                    if radio.fail_add {
                        return Err(ErrorKind::PermissionDenied.into());
                    }
                    for pair in [
                        ["ifname", "wlan1"],
                        ["ssid", "My Band"],
                        ["connection.uuid", "ours"],
                        ["autoconnect", "no"],
                        ["wifi-sec.key-mgmt", "wpa-psk"],
                        ["wifi-sec.psk-flags", "2"],
                    ] {
                        assert!(args.windows(2).any(|w| w == pair));
                    }
                }
                [
                    "connection",
                    "up",
                    "uuid",
                    "ours",
                    "ifname",
                    "wlan1",
                    "passwd-file",
                    "/dev/stdin",
                ] => {
                    if radio.fail_activation {
                        radio.active.clear();
                        return Err(ErrorKind::NotConnected.into());
                    }
                    radio.active = "ours".into();
                }
                ["connection", "delete", "uuid", "ours"] => {
                    if radio.fail_delete {
                        return Err(Error::other("deletion denied"));
                    }
                    if radio.active == "ours" {
                        radio.active.clear();
                    }
                }
                ["connection", "up", "uuid", "previous", "ifname", "wlan1"] => {
                    if radio.fail_restore {
                        return Err(Error::other("restore denied"));
                    }
                    radio.active = "previous".into()
                }
                _ => panic!("Unexpected command {args:?}"),
            }
            Ok(String::new())
        }),
    };
    let mut wifi = LinuxWifi::on_interface("wlan1".into(), Box::<TestPairing>::default());
    wifi.profile = Some(Arc::new(profile));
    (wifi, state)
}
