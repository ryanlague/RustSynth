//! Verify launch options and role-specific constraints.
use super::*;

#[test]
fn starting_a_conductor_requires_a_song_and_defaults_the_address() {
    let error = Args::try_parse_from(["figurine", "--role", "conductor", "--character", "Wren"])
        .err()
        .expect("missing song");
    assert_eq!(
        error.kind(),
        clap::error::ErrorKind::MissingRequiredArgument
    );

    let args = Args::try_parse_from([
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
        args.network.address(args.address).unwrap(),
        DEFAULT_CONDUCTOR
    );
    let (_, role) = args.into_startup().unwrap();
    assert!(matches!(role, Role::Conductor { song }
        if song == "dammit"));
}

#[test]
fn rejects_positional_song_and_controller_commands() {
    assert!(
        Args::try_parse_from([
            "figurine",
            "--role",
            "conductor",
            "--character",
            "Wren",
            "hey_jude"
        ])
        .is_err()
    );
    let (_, role) = Args::try_parse_from(["figurine", "--character", "Wren"])
        .unwrap()
        .into_startup()
        .unwrap();
    assert!(matches!(role, Role::Auto { song } if song == figurine::DEFAULT_SONG));
    for command in ["play", "pause", "stop", "change-song"] {
        assert!(Args::try_parse_from(["figurine", command]).is_err());
    }
}

#[test]
fn hotspot_never_falls_back_to_the_existing_network() {
    for role in ["bandmate", "conductor"] {
        let mut args = vec!["figurine", "--role", role, "--character", "Wren"];
        if role == "conductor" {
            args.extend(["--song", "hey_jude"]);
        }
        args.extend(["--network", "hotspot"]);
        let parsed = Args::try_parse_from(&args).unwrap();
        assert_eq!(
            parsed.network.address(parsed.address).unwrap(),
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
        let error = Args::try_parse_from(args)
            .unwrap()
            .into_startup()
            .err()
            .unwrap();
        assert_eq!(error.kind(), ErrorKind::ArgumentConflict);
    }
}

#[test]
fn bandmate_can_join_a_remote_conductor() {
    let remote: SocketAddr = "192.168.1.8:9500".parse().unwrap();
    let args = Args::try_parse_from([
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
    assert_eq!(args.network.address(args.address).unwrap(), remote);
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
    let args = Args::try_parse_from([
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
        Args::try_parse_from(args).unwrap().into_startup()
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
            Args::try_parse_from(&args).unwrap().input,
            InputMode::Remote
        ));
        let mut dev = args.clone();
        dev.push("--dev");
        assert!(matches!(
            Args::try_parse_from(dev).unwrap().input,
            InputMode::Terminal
        ));
        for mode in ["remote", "terminal", "button"] {
            let mut flags = args.clone();
            flags.extend(["--input", mode]);
            let parsed = Args::try_parse_from(&flags).unwrap();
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
                Args::try_parse_from(flags).err().unwrap().kind(),
                ErrorKind::ArgumentConflict
            );
        }
    }
}

#[test]
fn status_is_optional_and_independent_of_local_controls() {
    let base = ["figurine", "--role", "bandmate", "--character", "Wren"];
    let args = Args::try_parse_from(base).unwrap();
    assert!(
        args.status
            .outputs(Box::new(RemoteOnly))
            .unwrap()
            .1
            .is_none()
    );
    let parse = |extra: &[&str]| {
        Args::try_parse_from(base.into_iter().chain(extra.iter().copied())).unwrap()
    };
    let args = parse(&["--dev", "--status", "terminal"]);
    assert!(matches!(args.input, InputMode::Terminal));
    assert!(
        args.status
            .outputs(Box::new(RemoteOnly))
            .unwrap()
            .1
            .is_some()
    );
    #[cfg(feature = "preview")]
    {
        let args = parse(&["--input", "button", "--status", "simulated"]);
        assert!(matches!(args.status, StatusMode::Simulated));
    }
    #[cfg(not(target_os = "linux"))]
    assert!(
        parse(&["--status", "neopixel"])
            .status
            .outputs(Box::new(RemoteOnly))
            .is_err()
    );
}
