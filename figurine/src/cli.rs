use crate::{
    figurine::Figurine,
    input::{InputSource, RemoteOnly, TerminalInput},
    network::{
        ExistingNetwork, HOTSPOT_IP, LinuxWifi, NetworkProvider, StoredPairing, TcpConnector,
    },
    role::Role,
};
use clap::{CommandFactory, Parser, ValueEnum, error::ErrorKind};
use controller::{DEFAULT_CONDUCTOR, Schedule};
use engine::character::Character;
use std::net::SocketAddr;

#[derive(Clone, Copy, ValueEnum)]
enum CliRole {
    Conductor,
    Bandmate,
}

#[derive(Clone, Copy, ValueEnum)]
enum NetworkMode {
    Existing,
    Hotspot,
}

impl NetworkMode {
    fn address(self, address: Option<SocketAddr>) -> clap::error::Result<SocketAddr> {
        match (self, address) {
            (Self::Existing, address) => Ok(address.unwrap_or(DEFAULT_CONDUCTOR)),
            (Self::Hotspot, None) => {
                Ok(SocketAddr::new(HOTSPOT_IP.into(), DEFAULT_CONDUCTOR.port()))
            }
            (Self::Hotspot, Some(_)) => Err(Args::command().error(
                ErrorKind::ArgumentConflict,
                "--address is only available with --network existing",
            )),
        }
    }
}

#[derive(Parser)]
#[command(about = "Run a figurine")]
pub(crate) struct Args {
    /// Host a session or join an existing conductor.
    #[arg(long, value_enum)]
    role: CliRole,

    #[arg(long, help = format!("Figurine character. Choose from {}", Character::names()))]
    character: Character,

    /// Saved song ID, such as hey_jude. Required for conductors only.
    #[arg(long, required_if_eq("role", "conductor"))]
    song: Option<String>,

    #[arg(long, help = format!("Existing network listen or destination address (default {DEFAULT_CONDUCTOR})"))]
    address: Option<SocketAddr>,

    /// Use the current network or host/join the figurine Wi-Fi on Linux.
    #[arg(long, value_enum, default_value = "existing")]
    network: NetworkMode,

    #[arg(long, value_parser = clap::value_parser!(u64).range(1..),
          help = format!("Hotspot bandmate retry window in seconds (default {})", crate::config::RECOVERY_TIMEOUT_SECS))]
    recovery_timeout_secs: Option<u64>,

    #[arg(long, help = format!(
        "Bandmate join and exit timing. Choose from {}. Defaults to {}.",
        Schedule::names(), Schedule::DEFAULT_MEMBERSHIP
    ))]
    schedule: Option<Schedule>,

    /// Simulate device buttons with terminal keys.
    #[arg(long)]
    dev: bool,

    /// Minimum log level: off, error, warn, info, debug, or trace.
    #[arg(long, default_value_t = log::LevelFilter::Info)]
    pub(crate) log_level: log::LevelFilter,
}

impl Args {
    pub(crate) fn into_startup(self) -> clap::error::Result<(Figurine, Role)> {
        let role = match self.role {
            CliRole::Conductor if self.schedule.is_some() => {
                return Err(Self::command().error(
                    ErrorKind::ArgumentConflict,
                    "--schedule is only available with --role bandmate",
                ));
            }
            CliRole::Conductor => Role::Conductor {
                song: self.song.expect("--song is required for conductors"),
            },
            CliRole::Bandmate if self.song.is_some() => {
                return Err(Self::command().error(
                    ErrorKind::ArgumentConflict,
                    "--song is only available with --role conductor",
                ));
            }
            CliRole::Bandmate => Role::Bandmate {
                schedule: self.schedule.unwrap_or(Schedule::DEFAULT_MEMBERSHIP),
            },
        };
        if self.recovery_timeout_secs.is_some()
            && !matches!(
                (self.network, self.role),
                (NetworkMode::Hotspot, CliRole::Bandmate)
            )
        {
            return Err(Self::command().error(
                ErrorKind::ArgumentConflict,
                "--recovery-timeout-secs requires --role bandmate --network hotspot",
            ));
        }
        let address = self.network.address(self.address)?;
        let network_provider: Box<dyn NetworkProvider> = match self.network {
            NetworkMode::Existing => Box::new(ExistingNetwork),
            NetworkMode::Hotspot => {
                Box::new(LinuxWifi::new(Box::new(StoredPairing)).map_err(|error| {
                    Self::command().error(ErrorKind::InvalidValue, error.to_string())
                })?)
            }
        };
        let connector = Box::new(TcpConnector::new(address));
        let input: Box<dyn InputSource> = if self.dev {
            Box::new(TerminalInput::default())
        } else {
            Box::new(RemoteOnly)
        };
        let mut figurine = Figurine::new(self.character, network_provider, connector, input);
        if let Some(seconds) = self.recovery_timeout_secs {
            figurine = figurine.with_recovery_timeout(std::time::Duration::from_secs(seconds));
        }
        Ok((figurine, role))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starting_a_conductor_requires_a_song_and_defaults_the_address() {
        let error =
            Args::try_parse_from(["figurine", "--role", "conductor", "--character", "Wren"])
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
        assert!(Args::try_parse_from(["figurine", "--character", "Wren"]).is_err());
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
                "192.168.50.1:9000".parse().unwrap()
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
            args.extend(["--address", "127.0.0.1:9000"]);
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
                schedule: Schedule::NextNote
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
    fn dev_is_optional_for_both_roles() {
        for role in ["bandmate", "conductor"] {
            let mut args = vec!["figurine", "--role", role, "--character", "Robin"];
            if role == "conductor" {
                args.extend(["--song", "hey_jude"]);
            }
            assert!(!Args::try_parse_from(&args).unwrap().dev);
            args.push("--dev");
            assert!(Args::try_parse_from(&args).unwrap().dev);
        }
    }
}
