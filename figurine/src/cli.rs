use crate::{
    character::Character,
    conductor::HandoffPolicy,
    figurine::Figurine,
    input::{InputSource, RemoteOnly, TerminalInput},
    network::TcpConnector,
    role::Role,
};
use clap::{Parser, Subcommand};
use controller::DEFAULT_CONDUCTOR;
use std::net::SocketAddr;

#[derive(Parser)]
#[command(about = "Run a figurine")]
pub(crate) struct Args {
    #[command(subcommand)]
    command: Command,

    /// Address to listen on as conductor or connect to as bandmate.
    #[arg(long, default_value = DEFAULT_CONDUCTOR)]
    address: SocketAddr,

    /// Simulate device buttons with terminal keys.
    #[arg(long, global = true)]
    dev: bool,

    /// Minimum log level: off, error, warn, info, debug, or trace.
    #[arg(long, default_value = "info")]
    pub(crate) log_level: log::LevelFilter,
}

impl Args {
    pub(crate) fn into_startup(self) -> (Figurine, Role) {
        let (character, role) = match self.command {
            Command::StartConductor {
                song,
                character,
                handoff_policy,
            } => (
                character,
                Role::Conductor {
                    song,
                    handoff_policy,
                },
            ),
            Command::JoinBand { character } => (character, Role::Bandmate),
        };
        let connector = Box::new(TcpConnector::new(self.address));
        let input: Box<dyn InputSource> = if self.dev {
            Box::new(TerminalInput::default())
        } else {
            Box::new(RemoteOnly)
        };
        (Figurine::new(character, connector, input), role)
    }
}

#[derive(Subcommand)]
enum Command {
    /// Host a session and wait for a play command.
    StartConductor {
        /// Saved song ID without a path or extension, such as hey_jude.
        #[arg(long)]
        song: String,

        #[arg(long, help = format!("Figurine character. Choose from {}", Character::names()))]
        character: Character,

        /// When a changed track assignment takes effect during playback.
        #[arg(long = "schedule", value_enum, default_value = "next-note")]
        handoff_policy: HandoffPolicy,
    },

    /// Join a conductor as a bandmate.
    JoinBand {
        #[arg(long, help = format!("Figurine character. Choose from {}", Character::names()))]
        character: Character,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starting_a_conductor_requires_a_song_and_defaults_the_address() {
        let error = Args::try_parse_from(["figurine", "start-conductor", "--character", "Wren"])
            .err()
            .expect("missing song");
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );

        let args = Args::try_parse_from([
            "figurine",
            "start-conductor",
            "--song",
            "dammit",
            "--character",
            "Wren",
        ])
        .unwrap();
        assert_eq!(args.address.to_string(), DEFAULT_CONDUCTOR);
        let (_, role) = args.into_startup();
        assert!(
            matches!(role, Role::Conductor { song, handoff_policy: HandoffPolicy::NextNote }
            if song == "dammit")
        );
    }

    #[test]
    fn rejects_positional_song_and_controller_commands() {
        assert!(Args::try_parse_from(["figurine", "start-conductor", "hey_jude"]).is_err());
        for command in ["play", "pause", "stop", "change-song"] {
            assert!(Args::try_parse_from(["figurine", command]).is_err());
        }
    }

    #[test]
    fn bandmate_can_join_a_remote_conductor() {
        let remote: SocketAddr = "192.168.1.8:9500".parse().unwrap();
        let args = Args::try_parse_from([
            "figurine",
            "--address",
            "192.168.1.8:9500",
            "join-band",
            "--character",
            "Oriole",
        ])
        .unwrap();
        assert_eq!(args.address, remote);
        let (_, role) = args.into_startup();
        assert!(matches!(role, Role::Bandmate));
    }

    #[test]
    fn dev_is_optional_for_both_roles() {
        for role in ["join-band", "start-conductor"] {
            let mut args = vec!["figurine", role, "--character", "Robin"];
            if role == "start-conductor" {
                args.extend(["--song", "hey_jude"]);
            }
            assert!(!Args::try_parse_from(&args).unwrap().dev);
            args.push("--dev");
            assert!(Args::try_parse_from(&args).unwrap().dev);
        }
    }
}
