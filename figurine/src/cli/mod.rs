//! Parse launch options and assemble the dependencies for one figurine.
use crate::{
    input::{InputSource, RemoteOnly, TerminalInput},
    network::{
        ExistingNetwork, HOTSPOT_IP, LinuxWifi, NetworkProvider, StoredPairing, TcpConnector,
    },
    runtime::{Figurine, Role},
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

impl CliRole {
    fn resolve(
        self,
        song: Option<String>,
        schedule: Option<Schedule>,
    ) -> clap::error::Result<Role> {
        match self {
            Self::Conductor if schedule.is_some() => Err(Args::command().error(
                ErrorKind::ArgumentConflict,
                "--schedule is only available with --role bandmate",
            )),
            Self::Conductor => Ok(Role::Conductor {
                song: song.expect("--song is required for conductors"),
            }),
            Self::Bandmate if song.is_some() => Err(Args::command().error(
                ErrorKind::ArgumentConflict,
                "--song is only available with --role conductor",
            )),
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
            NetworkMode::Hotspot => {
                Box::new(LinuxWifi::new(Box::new(StoredPairing)).map_err(|error| {
                    Args::command().error(ErrorKind::InvalidValue, error.to_string())
                })?)
            }
        })
    }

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
        let role = self.role.resolve(self.song, self.schedule)?;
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
        let network_provider = self.network.provider()?;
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
mod tests;
