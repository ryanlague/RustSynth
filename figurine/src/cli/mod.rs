//! Parse launch options and assemble the dependencies for one figurine.
#[cfg(feature = "preview")]
mod preview;
use clap::{CommandFactory, Parser, ValueEnum, builder::ArgPredicate, error::ErrorKind};
use controller::{DEFAULT_CONDUCTOR, Schedule};
use engine::character::Character;
use figurine::{
    Figurine, Role,
    input::{InputSource, RemoteOnly, TerminalInput},
    network::{ExistingNetwork, HOTSPOT_IP, NetworkProvider, TcpConnector, hotspot},
    status::{self, StatusReporter},
};
use std::net::SocketAddr;

#[derive(Clone, Copy, ValueEnum)]
enum CliRole {
    Auto,
    Conductor,
    Bandmate,
}

impl CliRole {
    fn resolve(
        self,
        song: Option<String>,
        schedule: Option<Schedule>,
    ) -> clap::error::Result<Role> {
        match self {
            Self::Auto if schedule.is_none() => Ok(Role::Auto {
                song: song.unwrap_or_else(|| figurine::DEFAULT_SONG.into()),
            }),
            Self::Auto => Err(Args::conflict("--schedule requires --role bandmate")),
            Self::Conductor if schedule.is_some() => Err(Args::conflict(
                "--schedule is only available with --role bandmate",
            )),
            Self::Conductor => Ok(Role::Conductor {
                song: song.expect("--song is required for conductors"),
            }),
            Self::Bandmate if song.is_some() => {
                Err(Args::conflict("--song is unavailable with --role bandmate"))
            }
            Self::Bandmate => Ok(Role::Bandmate {
                schedule: schedule.unwrap_or(Schedule::DEFAULT_MEMBERSHIP),
            }),
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum NetworkMode {
    Existing,
    Hotspot,
}

impl NetworkMode {
    fn provider(self) -> clap::error::Result<Box<dyn NetworkProvider>> {
        Ok(match self {
            NetworkMode::Existing => Box::new(ExistingNetwork),
            NetworkMode::Hotspot => hotspot().map_err(|error| {
                Args::command().error(ErrorKind::InvalidValue, error.to_string())
            })?,
        })
    }

    fn address(self, address: Option<SocketAddr>) -> clap::error::Result<SocketAddr> {
        match (self, address) {
            (Self::Existing, address) => Ok(address.unwrap_or(DEFAULT_CONDUCTOR)),
            (Self::Hotspot, None) => {
                Ok(SocketAddr::new(HOTSPOT_IP.into(), DEFAULT_CONDUCTOR.port()))
            }
            (Self::Hotspot, Some(_)) => Err(Args::conflict(
                "--address is only available with --network existing",
            )),
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum InputMode {
    Remote,
    Button,
    Terminal,
}

impl InputMode {
    fn source(self) -> clap::error::Result<Box<dyn InputSource>> {
        match self {
            Self::Remote => Ok(Box::new(RemoteOnly)),
            Self::Terminal => Ok(Box::new(TerminalInput::default())),
            #[cfg(target_os = "linux")]
            Self::Button => Ok(Box::new(figurine::input::ButtonInput::gpio())),
            #[cfg(not(target_os = "linux"))]
            Self::Button => Err(Args::command().error(
                ErrorKind::InvalidValue,
                "--input button requires Linux GPIO on a Raspberry Pi",
            )),
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum StatusMode {
    Off,
    Terminal,
    #[cfg(feature = "preview")]
    Simulated,
    Neopixel,
}

type DeviceIo = (Box<dyn InputSource>, Option<Box<dyn StatusReporter>>);

impl StatusMode {
    fn outputs(self, input: Box<dyn InputSource>) -> std::io::Result<DeviceIo> {
        let reporter: Box<dyn StatusReporter> = match self {
            Self::Off => return Ok((input, None)),
            Self::Terminal => Box::new(status::TerminalReporter::default()),
            #[cfg(feature = "preview")]
            Self::Simulated => {
                let (input, reporter) = preview::simulated(input)?;
                return Ok((input, Some(reporter)));
            }
            #[cfg(target_os = "linux")]
            Self::Neopixel => status::neopixel()?,
            #[cfg(not(target_os = "linux"))]
            Self::Neopixel => {
                return Err(std::io::Error::other(
                    "--status neopixel requires Linux SPI",
                ));
            }
        };
        Ok((input, Some(reporter)))
    }
}

#[derive(Parser)]
#[command(about = "Run a figurine")]
pub(crate) struct Args {
    /// Discover a band on a trusted LAN, or explicitly host or join.
    #[arg(long, value_enum, default_value_t = CliRole::Auto)]
    role: CliRole,

    #[arg(long, help = format!("Figurine character. Choose from {}", Character::names()))]
    character: Character,

    #[arg(long, required_if_eq("role", "conductor"),
          help = format!("Saved song ID. Required for conductors, defaults to {} in auto mode.", figurine::DEFAULT_SONG))]
    song: Option<String>,

    #[arg(long, help = format!("Existing network listen or destination address (default {DEFAULT_CONDUCTOR})"))]
    address: Option<SocketAddr>,

    /// Use the current network or host/join the figurine Wi-Fi on Linux.
    #[arg(long, value_enum, default_value_t = NetworkMode::Existing)]
    network: NetworkMode,

    #[arg(long, value_parser = clap::value_parser!(u64).range(1..),
          help = format!("Hotspot bandmate retry window in seconds (default {})", figurine::RECOVERY_TIMEOUT_SECS))]
    recovery_timeout_secs: Option<u64>,

    #[arg(long, help = format!(
        "Bandmate join and exit timing. Choose from {}. Defaults to {}.",
        Schedule::names(), Schedule::DEFAULT_MEMBERSHIP
    ))]
    schedule: Option<Schedule>,

    /// Local controls. Remote commands remain available in every mode.
    #[arg(
        long,
        value_enum,
        default_value_t = InputMode::Remote,
        default_value_if("dev", ArgPredicate::IsPresent, "terminal"),
        conflicts_with = "dev"
    )]
    input: InputMode,

    /// Shortcut for --input terminal.
    #[arg(long)]
    dev: bool,

    /// Report local status.
    #[arg(long, value_enum, default_value_t = StatusMode::Off)]
    status: StatusMode,

    /// Minimum log level: off, error, warn, info, debug, or trace.
    #[arg(long, default_value_t = log::LevelFilter::Info)]
    pub(crate) log_level: log::LevelFilter,
}

impl Args {
    fn conflict(message: &str) -> clap::Error {
        Self::command().error(ErrorKind::ArgumentConflict, message)
    }

    pub(crate) fn into_startup(self) -> clap::error::Result<(Figurine, Role)> {
        let role = self.role.resolve(self.song, self.schedule)?;
        if self.recovery_timeout_secs.is_some()
            && !matches!(
                (self.network, self.role),
                (NetworkMode::Hotspot, CliRole::Bandmate)
            )
        {
            return Err(Self::conflict(
                "--recovery-timeout-secs requires --role bandmate --network hotspot",
            ));
        }
        let address = if matches!(self.role, CliRole::Auto) {
            if self.address.is_some() || matches!(self.network, NetworkMode::Hotspot) {
                return Err(Self::conflict(
                    "Automatic discovery uses the existing LAN. Use an explicit role for --address or --network hotspot",
                ));
            }
            SocketAddr::from((std::net::Ipv4Addr::UNSPECIFIED, DEFAULT_CONDUCTOR.port()))
        } else {
            self.network.address(self.address)?
        };
        let network_provider = self.network.provider()?;
        let connector = Box::new(TcpConnector::new(address));
        let input = self.input.source()?;
        let (input, reporter) = self.status.outputs(input).map_err(|e| {
            Self::command().error(ErrorKind::Io, format!("Cannot open status output: {e}"))
        })?;
        let mut figurine = Figurine::new(self.character, network_provider, connector, input);
        if let Some(reporter) = reporter {
            figurine = figurine.with_reporter(reporter);
        }
        if let Some(seconds) = self.recovery_timeout_secs {
            figurine = figurine.with_recovery_timeout(std::time::Duration::from_secs(seconds));
        }
        Ok((figurine, role))
    }
}

#[cfg(test)]
mod tests;
