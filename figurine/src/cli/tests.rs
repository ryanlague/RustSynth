//! Verify launch options and role-specific constraints.
use super::*;

// Role and control tests must never load or migrate local device settings.
fn parse_launch<I, T>(args: I) -> clap::error::Result<Args>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let mut args = Args::try_parse_from(args)?;
    args.config = Some("examples/config/headless.json".into());
    args.preferences = Some(std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()));
    Ok(args)
}

#[test]
fn unattended_startup_checks_settings_without_opening_hardware() {
    for (extra, valid) in [
        (vec![], true),
        (vec!["--input", "button", "--status", "neopixel"], true),
        (vec!["--input", "terminal"], false),
        (vec!["--network", "hotspot"], false),
    ] {
        let args = parse_launch(["figurine", "--check-service"].into_iter().chain(extra)).unwrap();
        assert_eq!(args.validate_service().is_ok(), valid);
        assert!(!args.preferences.unwrap().exists());
    }
}

#[test]
fn conductor_defaults_to_its_first_song_and_rejects_unowned_songs() {
    let base = ["figurine", "--role", "conductor", "--character", "Linnet"];
    let parse = |extra: &[&str]| {
        parse_launch(base.into_iter().chain(extra.iter().copied()))
            .unwrap()
            .into_startup()
    };
    assert!(matches!(parse(&[]).unwrap().1, Role::Conductor {song} if song=="fur_elise"));
    assert!(parse(&["--song", "dammit"]).is_err());
    assert!(parse(&["--song", "dammit", "--unrestricted"]).is_ok());
}

#[test]
fn conductor_accepts_owned_song_and_defaults_the_address() {
    let args = parse_launch([
        "figurine",
        "--role",
        "conductor",
        "--song",
        "dammit",
        "--character",
        "Wren",
    ])
    .unwrap();
    assert_eq!(
        network_address(args.network.unwrap_or_default(), args.address).unwrap(),
        DEFAULT_CONDUCTOR
    );
    let (_, role) = args.into_startup().unwrap();
    assert!(matches!(role, Role::Conductor { song }
        if song == "dammit"));
}

#[test]
fn rejects_positional_song_and_controller_commands() {
    assert!(
        parse_launch([
            "figurine",
            "--role",
            "conductor",
            "--character",
            "Wren",
            "hey_jude"
        ])
        .is_err()
    );
    let (_, role) = parse_launch(["figurine", "--character", "Wren"])
        .unwrap()
        .into_startup()
        .unwrap();
    assert!(matches!(role, Role::Auto { song: None }));
    for command in ["play", "pause", "stop", "change-song"] {
        assert!(parse_launch(["figurine", command]).is_err());
    }
}

#[test]
fn hotspot_never_falls_back_to_the_existing_network() {
    for role in ["bandmate", "conductor"] {
        let mut args = vec!["figurine", "--role", role, "--character", "Wren"];
        if role == "conductor" {
            args.extend(["--song", "dammit"]);
        }
        args.extend(["--network", "hotspot"]);
        let parsed = parse_launch(&args).unwrap();
        assert_eq!(
            network_address(parsed.network.unwrap(), parsed.address).unwrap(),
            SocketAddr::from((HOTSPOT_IP, DEFAULT_CONDUCTOR.port()))
        );
        #[cfg(not(target_os = "linux"))]
        assert!(
            parsed
                .into_startup()
                .err()
                .unwrap()
                .to_string()
                .contains("requires Linux")
        );
        let address = DEFAULT_CONDUCTOR.to_string();
        args.extend(["--address", &address]);
        let error = parse_launch(args).unwrap().into_startup().err().unwrap();
        assert_eq!(error.kind(), ErrorKind::ArgumentConflict);
    }
}

#[test]
fn bandmate_can_join_a_remote_conductor() {
    let remote: SocketAddr = "192.168.1.8:9500".parse().unwrap();
    let args = parse_launch([
        "figurine",
        "--address",
        "192.168.1.8:9500",
        "--network",
        "existing",
        "--role",
        "bandmate",
        "--character",
        "Oriole",
    ])
    .unwrap();
    assert_eq!(
        network_address(args.network.unwrap_or_default(), args.address).unwrap(),
        remote
    );
    let (_, role) = args.into_startup().unwrap();
    assert!(matches!(
        role,
        Role::Bandmate {
            schedule: Schedule::DEFAULT_MEMBERSHIP
        }
    ));
}

#[test]
fn song_and_schedule_are_role_specific() {
    let args = parse_launch([
        "figurine",
        "--role",
        "bandmate",
        "--character",
        "Wren",
        "--song",
        "dammit",
    ])
    .unwrap();
    assert_eq!(
        args.into_startup().err().unwrap().kind(),
        ErrorKind::ArgumentConflict
    );
    let parse = |role| {
        let mut args = vec![
            "figurine",
            "--role",
            role,
            "--character",
            "Wren",
            "--schedule",
            "next-beat",
        ];
        if role == "conductor" {
            args.extend(["--song", "dammit"]);
        }
        parse_launch(args).unwrap().into_startup()
    };
    assert_eq!(
        parse("conductor").err().unwrap().kind(),
        ErrorKind::ArgumentConflict
    );
    assert!(matches!(
        parse("bandmate").unwrap().1,
        Role::Bandmate {
            schedule: Schedule::NextBeat
        }
    ));
}

#[test]
fn input_modes_work_for_both_roles_and_conflict_with_dev() {
    for role in ["bandmate", "conductor"] {
        let mut args = vec!["figurine", "--role", role, "--character", "Robin"];
        if role == "conductor" {
            args.extend(["--song", "hey_jude"]);
        }
        assert!(matches!(
            parse_launch(&args).unwrap().device().unwrap().input,
            InputMode::Remote
        ));
        let mut dev = args.clone();
        dev.push("--dev");
        assert!(matches!(
            parse_launch(dev).unwrap().device().unwrap().input,
            InputMode::Terminal
        ));
        for mode in ["remote", "terminal", "button"] {
            let mut flags = args.clone();
            flags.extend(["--input", mode]);
            let parsed = parse_launch(&flags).unwrap();
            if mode == "button" && !cfg!(target_os = "linux") {
                assert_eq!(
                    parsed.into_startup().err().unwrap().kind(),
                    ErrorKind::InvalidValue
                );
            } else {
                parsed.into_startup().unwrap();
            }
            flags.push("--dev");
            assert_eq!(
                parse_launch(flags).err().unwrap().kind(),
                ErrorKind::ArgumentConflict
            );
        }
    }
}

#[test]
fn status_is_optional_and_independent_of_local_controls() {
    let base = ["figurine", "--role", "bandmate", "--character", "Wren"];
    let args = parse_launch(base).unwrap();
    assert!(args.device().unwrap().status.reporter().unwrap().is_none());
    let parse =
        |extra: &[&str]| parse_launch(base.into_iter().chain(extra.iter().copied())).unwrap();
    let args = parse(&["--dev", "--status", "terminal"]);
    assert!(matches!(args.device().unwrap().input, InputMode::Terminal));
    assert!(args.device().unwrap().status.reporter().unwrap().is_some());
    #[cfg(not(target_os = "linux"))]
    assert!(
        parse(&["--status", "neopixel"])
            .device()
            .unwrap()
            .status
            .reporter()
            .is_err()
    );
}

#[test]
fn file_settings_yield_to_explicit_arguments_and_dev() {
    let parse = |extra: &[&str]| {
        Args::try_parse_from(
            [
                "figurine",
                "--config",
                "examples/config/pi.json",
                "--preferences",
                "examples/config/preferences.json",
            ]
            .into_iter()
            .chain(extra.iter().copied()),
        )
        .unwrap()
        .resolve()
        .unwrap()
    };
    let pi = parse(&[]);
    assert_eq!(pi.device.character.to_string(), "Robin");
    assert!(matches!(pi.device.input, InputMode::Button));
    assert!(matches!(pi.device.status, StatusMode::Neopixel));
    assert_eq!(pi.preferences.levels().gain(), 0.2);
    let local = parse(&[
        "--character",
        "Wren",
        "--dev",
        "--status",
        "terminal",
        "--role",
        "conductor",
    ]);
    assert!(matches!(local.device.input, InputMode::Terminal));
    assert!(matches!(local.device.status, StatusMode::Terminal));
    assert!(matches!(local.role,Role::Conductor{song} if song=="dammit"));
    let explicit = parse(&["--input", "remote", "--status", "off"]);
    assert!(matches!(explicit.device.input, InputMode::Remote));
    assert!(matches!(explicit.device.status, StatusMode::Off));
}

#[test]
fn network_override_and_role_validation_precede_hardware_startup() {
    let path = std::env::temp_dir().join(format!("{}.json", uuid::Uuid::new_v4()));
    let original = r#"{"network":"hotspot"}"#;
    std::fs::write(&path, original).unwrap();
    let parse = |extra: &[&str]| {
        Args::try_parse_from(
            [
                "figurine",
                "--config",
                "examples/config/headless.json",
                "--preferences",
                path.to_str().unwrap(),
            ]
            .into_iter()
            .chain(extra.iter().copied()),
        )
        .unwrap()
        .resolve()
    };
    assert_eq!(
        parse(&[]).err().unwrap().kind(),
        ErrorKind::ArgumentConflict
    );
    assert_eq!(
        parse(&["--role", "bandmate"]).unwrap().network,
        NetworkMode::Hotspot
    );
    assert_eq!(
        parse(&["--network", "existing"]).unwrap().network,
        NetworkMode::Existing
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn malformed_or_missing_explicit_device_file_fails_even_with_cli_character() {
    let path = std::env::temp_dir().join(format!("{}.json", uuid::Uuid::new_v4()));
    let args = Args::try_parse_from([
        "figurine",
        "--config",
        path.to_str().unwrap(),
        "--character",
        "Robin",
    ])
    .unwrap();
    assert!(args.device().is_err());
    for contents in [
        r#"{}"#,
        r#"{"character":"unknown"}"#,
        r#"{"character":"Robin","network":"existing"}"#,
        r#"{"character":"Wren","input":"unknown"}"#,
        r#"{"character":"Wren","status":"invalid"}"#,
        "{",
        r#"{"character":"Wren"} {}"#,
    ] {
        std::fs::write(&path, contents).unwrap();
        assert!(
            args.device()
                .err()
                .unwrap()
                .to_string()
                .contains(path.to_str().unwrap())
        );
    }
    std::fs::write(&path, r#"{"character":"Wren","input":"bad"}"#).unwrap();
    assert!(args.device().err().unwrap().to_string().contains("input:"));
    std::fs::write(&path, r#"{"character":"Wren"}"#).unwrap();
    let device = args.device().unwrap();
    assert!(matches!(device.input, InputMode::Remote));
    assert!(matches!(device.status, StatusMode::Off));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn writable_paths_cannot_replace_the_device_file() {
    for flag in ["--preferences", "--volume-file", "--diagnostics-log"] {
        let args =
            Args::try_parse_from(["figurine", "--config", "device.json", flag, "./device.json"])
                .unwrap();
        assert_eq!(
            args.resolve().err().unwrap().kind(),
            ErrorKind::ArgumentConflict
        );
    }
}

#[test]
fn hardware_settings_are_validated_before_opening_drivers() {
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let args = Args::try_parse_from(["figurine", "--config", path.to_str().unwrap()]).unwrap();
    for board in ["pi-4", "pi-zero-2-w", "development", "unknown"] {
        std::fs::write(
            &path,
            format!(r#"{{"character":"Robin","hardware":"{board}"}}"#),
        )
        .unwrap();
        let device = args.device();
        if board == "unknown" {
            assert!(device.err().unwrap().to_string().contains("hardware"));
        } else {
            assert_eq!(device.unwrap().hardware.as_deref(), Some(board));
        }
    }
    std::fs::remove_file(path).unwrap();
}
