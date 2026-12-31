//! Parse launch options and assemble the dependencies for one figurine.
mod device_config;
mod diagnostics;
use clap::{CommandFactory, Parser, ValueEnum, builder::ArgPredicate, error::ErrorKind};
use controller::{DEFAULT_CONDUCTOR, Schedule};
use device_config::DeviceConfig;
use engine::character::Character;
use figurine::{
    Figurine, Role,
    input::{InputSource, RemoteOnly, TerminalInput},
    network::{ExistingNetwork, HOTSPOT_IP, NetworkProvider, TcpConnector, hotspot},
    preferences::{DEFAULT_PREFERENCES_FILE, NetworkMode, Preferences},
    status::{self, StatusReporter},
};
use serde::Deserialize;
use std::{net::SocketAddr, path::PathBuf};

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
        character: Character,
        unrestricted: bool,
        schedule: Option<Schedule>,
    ) -> clap::error::Result<Role> {
        match self {
            Self::Auto if schedule.is_none() => {
                if !unrestricted && let Some(name) = &song {
                    character
                        .require_song(name)
                        .map_err(|e| Args::conflict(&e))?;
                }
                Ok(Role::Auto { song })
            }
            Self::Auto => Err(Args::conflict("--schedule requires --role bandmate")),
            Self::Conductor if schedule.is_some() => Err(Args::conflict(
                "--schedule is only available with --role bandmate",
            )),
            Self::Conductor => Ok(Role::Conductor {
                song: figurine::initial_song(character, song, unrestricted)
                    .map_err(|e| Args::conflict(&e))?,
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

fn network_address(
    network: NetworkMode,
    address: Option<SocketAddr>,
) -> clap::error::Result<SocketAddr> {
    match (network, address) {
        (NetworkMode::Existing, address) => Ok(address.unwrap_or(DEFAULT_CONDUCTOR)),
        (NetworkMode::Hotspot, None) => {
            Ok(SocketAddr::new(HOTSPOT_IP.into(), DEFAULT_CONDUCTOR.port()))
        }
        (NetworkMode::Hotspot, Some(_)) => Err(Args::conflict(
            "--address is only available with --network existing",
        )),
    }
}

#[derive(Clone, Copy, Default, ValueEnum, Deserialize)]
#[serde(rename_all = "lowercase")]
enum InputMode {
    #[default]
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

#[derive(Clone, Copy, Default, ValueEnum, Deserialize)]
#[serde(rename_all = "lowercase")]
enum StatusMode {
    #[default]
    Off,
    Terminal,
    Neopixel,
}

impl StatusMode {
    fn reporter(self) -> std::io::Result<Option<Box<dyn StatusReporter>>> {
        let reporter: Box<dyn StatusReporter> = match self {
            Self::Off => return Ok(None),
            Self::Terminal => Box::new(status::TerminalReporter::default()),
            #[cfg(target_os = "linux")]
            Self::Neopixel => status::neopixel()?,
            #[cfg(not(target_os = "linux"))]
            Self::Neopixel => {
                return Err(std::io::Error::other(
                    "--status neopixel requires Linux SPI",
                ));
            }
        };
        Ok(Some(reporter))
    }
}

#[derive(Parser)]
#[command(about = "Run a figurine")]
pub(crate) struct Args {
    #[arg(long, help = format!("Read-only device configuration (default {})", device_config::DEFAULT_PATH))]
    config: Option<PathBuf>,

    /// Discover a band on a trusted LAN, or explicitly host or join.
    #[arg(long, value_enum, default_value_t = CliRole::Auto)]
    role: CliRole,

    #[arg(long, help = format!("Figurine character. Choose from {}", Character::names()))]
    character: Option<Character>,

    /// Initial song ID. Defaults to the character's first owned song.
    #[arg(long)]
    song: Option<String>,

    /// Start a band with all songs and keep playing across manual leadership transfers.
    #[arg(long)]
    unrestricted: bool,

    #[arg(long, help = format!("Existing network listen or destination address (default {DEFAULT_CONDUCTOR})"))]
    address: Option<SocketAddr>,

    /// Use the current network or host/join the figurine Wi-Fi on Linux.
    #[arg(long, value_enum)]
    network: Option<NetworkMode>,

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
        default_value_if("dev", ArgPredicate::IsPresent, "terminal"),
        conflicts_with = "dev"
    )]
    input: Option<InputMode>,

    /// Shortcut for --input terminal.
    #[arg(long)]
    dev: bool,

    /// Report local status.
    #[arg(long, value_enum)]
    status: Option<StatusMode>,

    #[arg(long, help = format!("Mutable device preferences (default {DEFAULT_PREFERENCES_FILE})"))]
    preferences: Option<PathBuf>,

    /// Override only the volume storage with a standalone file.
    #[arg(long)]
    volume_file: Option<PathBuf>,

    /// Write device health to a new CSV file once per second.
    #[arg(long)]
    diagnostics_log: Option<PathBuf>,

    /// Validate unattended startup without opening audio, network or peripherals.
    #[arg(long)]
    pub(crate) check_service: bool,

    /// Minimum log level: off, error, warn, info, debug, or trace.
    #[arg(long, default_value_t = log::LevelFilter::Info)]
    pub(crate) log_level: log::LevelFilter,
}

struct Startup {
    device: DeviceConfig,
    network: NetworkMode,
    connector: TcpConnector,
    preferences: Preferences,
    role: Role,
}

impl Args {
    fn conflict(message: &str) -> clap::Error {
        Self::command().error(ErrorKind::ArgumentConflict, message)
    }

    fn connector(&self, network: NetworkMode) -> clap::error::Result<TcpConnector> {
        if self.recovery_timeout_secs.is_some()
            && !matches!(
                (network, self.role),
                (NetworkMode::Hotspot, CliRole::Bandmate)
            )
        {
            return Err(Self::conflict(
                "--recovery-timeout-secs requires --role bandmate --network hotspot",
            ));
        }
        if matches!(self.role, CliRole::Auto) {
            if self.address.is_some() || network == NetworkMode::Hotspot {
                return Err(Self::conflict(
                    "Automatic discovery uses the existing LAN. Use an explicit role for --address or --network hotspot",
                ));
            }
            return Ok(TcpConnector::lan());
        }
        Ok(TcpConnector::new(network_address(network, self.address)?))
    }

    fn device(&self) -> clap::error::Result<DeviceConfig> {
        DeviceConfig::resolve(self).map_err(|e| Self::command().error(ErrorKind::InvalidValue, e))
    }

    fn validate_paths(&self) -> clap::error::Result<()> {
        use std::path::Path;
        let device = self
            .config
            .as_deref()
            .unwrap_or(Path::new(device_config::DEFAULT_PATH));
        let prefs = self
            .preferences
            .as_deref()
            .unwrap_or(Path::new(DEFAULT_PREFERENCES_FILE));
        let volume = self.volume_file.as_deref();
        use figurine::settings::same_path;
        if same_path(device, prefs) || volume.is_some_and(|path| same_path(device, path)) {
            return Err(Self::conflict(
                "Device configuration and writable settings must use different files",
            ));
        }
        if let Some(log) = self.diagnostics_log.as_deref()
            && [Some(device), Some(prefs), volume]
                .into_iter()
                .flatten()
                .any(|path| same_path(log, path))
        {
            return Err(Self::conflict(
                "--diagnostics-log must be separate from device and preference files",
            ));
        }
        Ok(())
    }

    fn resolve(&self) -> clap::error::Result<Startup> {
        self.validate_paths()?;
        let device = self.device()?;
        let role = self.role.resolve(
            self.song.clone(),
            device.character,
            self.unrestricted,
            self.schedule,
        )?;
        if let Role::Auto { song: Some(song) } | Role::Conductor { song } = &role {
            engine::storage::songs::get(song).map_err(|e| {
                Self::command().error(ErrorKind::InvalidValue, format!("Invalid song {song}: {e}"))
            })?;
        }
        let preferences = Preferences::open(self.preferences.clone(), self.volume_file.clone())
            .map_err(|e| {
                Self::command().error(ErrorKind::Io, format!("Cannot load preferences: {e}"))
            })?;
        let network = self.network.unwrap_or(preferences.network);
        let connector = self.connector(network)?;
        Ok(Startup {
            device,
            network,
            connector,
            preferences,
            role,
        })
    }

    pub(crate) fn validate_service(&self) -> Result<(), Box<dyn std::error::Error>> {
        let startup = self.resolve()?;
        if matches!(startup.device.input, InputMode::Terminal) {
            return Err("A service requires remote or button input".into());
        }
        // An automatic player may be the first device to power on.
        if let Role::Auto { song } = startup.role {
            figurine::initial_song(startup.device.character, song, self.unrestricted)?;
        }
        Ok(())
    }

    pub(crate) fn into_startup(self) -> clap::error::Result<(Figurine, Role)> {
        let Startup {
            device,
            network,
            connector,
            preferences,
            role,
        } = self.resolve()?;
        let network_provider: Box<dyn NetworkProvider> = match network {
            NetworkMode::Existing => Box::new(ExistingNetwork),
            NetworkMode::Hotspot => hotspot().map_err(|error| {
                Self::command().error(ErrorKind::InvalidValue, error.to_string())
            })?,
        };
        figurine::installation::configure(device.hardware.as_deref())
            .map_err(|e| Self::command().error(ErrorKind::InvalidValue, e))?;
        let input = device.input.source()?;
        let reporter = device.status.reporter().map_err(|e| {
            Self::command().error(ErrorKind::Io, format!("Cannot open status output: {e}"))
        })?;
        let volume = preferences.into_volume().map_err(|e| {
            Self::command().error(ErrorKind::Io, format!("Cannot import saved volume: {e}"))
        })?;
        let mut figurine = Figurine::new(
            device.character,
            network_provider,
            Box::new(connector),
            input,
        )
        .with_unrestricted(self.unrestricted)
        .with_volume(volume);
        let reporter = match self.diagnostics_log {
            Some(path) => Some(diagnostics::record(&path, reporter).map_err(|e| {
                Self::command().error(
                    ErrorKind::Io,
                    format!("Cannot start diagnostics at {}: {e}", path.display()),
                )
            })?),
            None => reporter,
        };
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
