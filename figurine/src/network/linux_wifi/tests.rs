use super::super::pairing::WifiCredentials;
use super::*;
use std::sync::Mutex;

#[test]
fn each_temporary_profile_gets_its_own_random_uuid() {
    let create = || {
        Profile::new(
            "wlan0".into(),
            WifiCredentials::new("Test Band".into(), "sample key").unwrap(),
        )
    };
    let first = create().uuid;
    assert_eq!(uuid::Uuid::parse_str(&first).unwrap().get_version_num(), 4);
    assert_ne!(first, create().uuid);
}

#[derive(Default)]
struct Radio {
    active: String,
    device_state: Option<&'static str>,
    commands: Vec<Vec<String>>,
    fail_activation: bool,
    fail_add: bool,
    fail_delete: bool,
    fail_restore: bool,
    missing: bool,
    switch_during_scan: Option<String>,
}

fn simulated(active: &str) -> (LinuxWifi, Arc<Mutex<Radio>>) {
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

#[test]
fn host_uses_shared_subnet_and_restores_previous_connection() {
    let (mut wifi, state) = simulated("previous");
    wifi.init_network().unwrap();
    {
        let mut radio = state.lock().unwrap();
        assert_eq!(radio.active, "ours");
        let add = &radio.commands[1];
        for pair in [
            ["wifi.mode", "ap"],
            ["ipv4.method", "shared"],
            ["ipv4.addresses", "192.168.50.1/24"],
        ] {
            assert!(add.windows(2).any(|w| w == pair));
        }
        radio.active.clear();
    }
    wifi.profile.as_ref().unwrap().recover_hotspot().unwrap();
    assert_eq!(state.lock().unwrap().active, "ours");
    wifi.disconnect().unwrap();
    assert_eq!(state.lock().unwrap().active, "previous");
}

#[test]
fn client_reuses_profile_when_conductor_appears_or_wifi_drops() {
    let (mut wifi, state) = simulated("--");
    state.lock().unwrap().fail_activation = true;
    assert_eq!(
        wifi.join_network().unwrap_err().kind(),
        ErrorKind::NotConnected
    );
    state.lock().unwrap().fail_activation = false;
    wifi.join_network().unwrap();
    wifi.join_network().unwrap();
    state.lock().unwrap().active.clear();
    wifi.join_network().unwrap();
    wifi.disconnect().unwrap();
    let radio = state.lock().unwrap();
    assert!(radio.active.is_empty());
    assert!(
        radio
            .commands
            .iter()
            .find(|cmd| cmd[1] == "add")
            .unwrap()
            .windows(2)
            .any(|w| w == ["ipv4.method", "auto"])
    );
    let count = |op: &str| radio.commands.iter().filter(|args| args[1] == op).count();
    assert_eq!(count("add"), 1);
    assert_eq!(count("up"), 3);
    assert_eq!(count("delete"), 1);
}

#[test]
fn failed_activation_cleans_up_once_and_failed_add_never_deletes() {
    for fail_add in [false, true] {
        let (mut wifi, state) = simulated("previous");
        state.lock().unwrap().fail_add = fail_add;
        state.lock().unwrap().fail_activation = true;
        assert!(wifi.init_network().is_err());
        wifi.disconnect().unwrap();
        wifi.disconnect().unwrap();
        let radio = state.lock().unwrap();
        assert_eq!(radio.active, "previous");
        assert_eq!(
            radio.commands.iter().filter(|c| c[1] == "delete").count(),
            usize::from(!fail_add)
        );
    }
}

#[test]
fn shutdown_respects_a_new_connection_chosen_by_the_user() {
    let (mut wifi, state) = simulated("previous");
    wifi.join_network().unwrap();
    state.lock().unwrap().active = "new".into();
    wifi.disconnect().unwrap();
    assert_eq!(state.lock().unwrap().active, "new");
}

#[test]
fn a_similar_ssid_does_not_trigger_a_network_switch() {
    let (mut wifi, state) = simulated("previous");
    state.lock().unwrap().missing = true;
    assert_eq!(
        wifi.join_network().unwrap_err().kind(),
        ErrorKind::NotConnected
    );
    wifi.disconnect().unwrap();
    let radio = state.lock().unwrap();
    assert_eq!(radio.active, "previous");
    assert_eq!(radio.commands.len(), 1);
}

#[test]
fn hotspot_watchdog_leaves_another_active_network_alone() {
    let (mut wifi, state) = simulated("previous");
    wifi.init_network().unwrap();
    state.lock().unwrap().active = "chosen".into();
    wifi.profile.as_ref().unwrap().recover_hotspot().unwrap();
    assert_eq!(state.lock().unwrap().active, "chosen");
    wifi.disconnect().unwrap();
    assert_eq!(state.lock().unwrap().active, "chosen");
}

#[test]
fn cleanup_reports_both_failures_and_attempts_restoration_after_failed_deletion() {
    let (mut wifi, state) = simulated("previous");
    wifi.join_network().unwrap();
    state.lock().unwrap().fail_delete = true;
    state.lock().unwrap().fail_restore = true;
    let error = wifi.disconnect().unwrap_err().to_string();
    assert!(error.contains("deletion denied"), "{error}");
    assert!(error.contains("restore denied"), "{error}");
}

#[test]
fn waiting_for_the_ssid_does_not_use_the_activation_failure_budget() {
    let (mut wifi, state) = simulated("previous");
    state.lock().unwrap().missing = true;
    for _ in 0..=MAX_ACTIVATION_FAILURES {
        assert_eq!(
            wifi.join_network().unwrap_err().kind(),
            ErrorKind::NotConnected
        );
    }
    state.lock().unwrap().missing = false;
    state.lock().unwrap().fail_activation = true;
    for _ in 1..MAX_ACTIVATION_FAILURES {
        assert_eq!(
            wifi.join_network().unwrap_err().kind(),
            ErrorKind::NotConnected
        );
    }
    let error = wifi.join_network().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert!(error.to_string().contains("passphrase"));
    wifi.disconnect().unwrap();
    assert_eq!(state.lock().unwrap().active, "previous");
}

#[derive(Default)]
struct TestPairing {
    hosted: bool,
    joined: bool,
}

impl PairingMechanism for TestPairing {
    fn host(&mut self) -> Result<WifiCredentials> {
        assert!(!self.hosted, "host pairing repeated");
        self.hosted = true;
        WifiCredentials::new("Hosted".into(), "test passphrase")
    }

    fn join(&mut self) -> Result<WifiCredentials> {
        assert!(!self.joined, "client pairing repeated");
        self.joined = true;
        WifiCredentials::new("Joined".into(), "test passphrase")
    }
}

#[test]
fn pairing_runs_once_per_session_for_the_selected_role() {
    let mut wifi = LinuxWifi::on_interface("wlan0".into(), Box::<TestPairing>::default());
    for _ in 0..2 {
        let profile = wifi.profile(Mode::AccessPoint).unwrap();
        assert_eq!(profile.credentials.ssid(), "Hosted");
    }
    wifi.disconnect().unwrap();
    for _ in 0..2 {
        let profile = wifi.profile(Mode::Client).unwrap();
        assert_eq!(profile.credentials.ssid(), "Joined");
    }
}

#[test]
fn late_activation_resets_the_retry_budget() {
    let (mut wifi, state) = simulated("previous");
    state.lock().unwrap().fail_activation = true;
    for _ in 1..MAX_ACTIVATION_FAILURES {
        assert_eq!(
            wifi.join_network().unwrap_err().kind(),
            ErrorKind::NotConnected
        );
    }
    state.lock().unwrap().active = "ours".into();
    wifi.join_network().unwrap();
    state.lock().unwrap().active.clear();
    assert_eq!(
        wifi.join_network().unwrap_err().kind(),
        ErrorKind::NotConnected
    );
    wifi.disconnect().unwrap();
}

#[test]
fn reconnect_waits_while_an_unrelated_network_is_active() {
    let (mut wifi, state) = simulated("previous");
    wifi.join_network().unwrap();
    state.lock().unwrap().active = "chosen".into();
    let result = wifi.join_network();
    assert_eq!(state.lock().unwrap().active, "chosen");
    assert_eq!(result.unwrap_err().kind(), ErrorKind::NotConnected);

    // NetworkManager can automatically fall back to the original connection.
    state.lock().unwrap().active = "previous".into();
    wifi.join_network().unwrap();
    assert_eq!(state.lock().unwrap().active, "ours");
    wifi.disconnect().unwrap();
    assert_eq!(state.lock().unwrap().active, "previous");
}

#[test]
fn cancelled_conductor_leaves_the_radio_untouched() {
    use crate::{figurine::Figurine, input::RemoteOnly, network::TcpConnector, role::Role};
    let (wifi, state) = simulated("previous");
    let figurine = Figurine::new(
        "Wren".parse().unwrap(),
        Box::new(wifi),
        Box::new(TcpConnector::new(controller::DEFAULT_CONDUCTOR)),
        Box::new(RemoteOnly),
    );
    figurine.exit_callback()();
    figurine
        .run(Role::Conductor {
            song: "hey_jude".into(),
        })
        .unwrap();
    assert!(state.lock().unwrap().commands.is_empty());
}

#[test]
fn a_network_selected_during_a_rescan_survives_reconnect_and_cleanup() {
    let (mut wifi, state) = simulated("previous");
    wifi.join_network().unwrap();
    {
        let mut radio = state.lock().unwrap();
        radio.active.clear();
        radio.switch_during_scan = Some("chosen".into());
    }
    assert_eq!(
        wifi.join_network().unwrap_err().kind(),
        ErrorKind::NotConnected
    );
    wifi.disconnect().unwrap();
    assert_eq!(state.lock().unwrap().active, "chosen");
}

#[test]
fn pending_ip_assignment_does_not_start_tcp_or_reset_activation_failures() {
    let (mut wifi, state) = simulated("previous");
    state.lock().unwrap().fail_activation = true;
    for _ in 1..MAX_ACTIVATION_FAILURES {
        assert_eq!(
            wifi.join_network().unwrap_err().kind(),
            ErrorKind::NotConnected
        );
    }
    {
        let mut radio = state.lock().unwrap();
        radio.active = "ours".into();
        radio.device_state = Some("70 (connecting (getting IP configuration))");
    }
    assert_eq!(
        wifi.join_network().unwrap_err().kind(),
        ErrorKind::NotConnected
    );
    state.lock().unwrap().active.clear();
    assert_eq!(wifi.join_network().unwrap_err().kind(), ErrorKind::Other);
    wifi.disconnect().unwrap();
}

#[test]
fn a_malformed_device_state_reports_an_error_instead_of_retrying_forever() {
    let (mut wifi, state) = simulated("previous");
    wifi.join_network().unwrap();
    state.lock().unwrap().device_state = Some("unknown");
    assert_eq!(
        wifi.join_network().unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    wifi.disconnect().unwrap();
}

#[test]
fn stranded_bandmate_exits_and_restores_the_previous_connection() {
    use crate::{figurine::Figurine, input::RemoteOnly, network::TcpConnector, role::Role};
    let (wifi, radio) = simulated("previous");
    radio.lock().unwrap().fail_activation = true;
    let figurine = Figurine::new(
        "Wren".parse().unwrap(),
        Box::new(wifi),
        Box::new(TcpConnector::new(controller::DEFAULT_CONDUCTOR)),
        Box::new(RemoteOnly),
    )
    .with_recovery_timeout(Duration::from_millis(10));
    let error = figurine
        .run(Role::Bandmate {
            schedule: protocol::Schedule::NextNote,
        })
        .unwrap_err();
    assert!(error.to_string().contains("recovery timed out"));
    assert_eq!(radio.lock().unwrap().active, "previous");
}
