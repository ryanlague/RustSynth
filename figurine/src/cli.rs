use crate::character::Character;
use crate::conductor::Schedule;
use crate::player;
use crate::protocol;
use crate::session;

use clap::{Parser, Subcommand};
use rust_synth_engine::song::Song;
use std::error::Error;
use std::net::SocketAddr;

const DEFAULT_CONDUCTOR: &str = "127.0.0.1:9000";

#[derive(Parser)]
#[command(about = "Run a figurine or control a band session")]
pub(crate) struct Args {
    #[command(subcommand)]
    pub(crate) command: Command,

    /// Session listener address and port.
    #[arg(long, default_value = DEFAULT_CONDUCTOR)]
    pub(crate) address: SocketAddr,

    /// Minimum log level: off, error, warn, info, debug, or trace.
    #[arg(long, default_value = "info")]
    pub(crate) log_level: log::LevelFilter,
}

#[derive(clap::Args, Copy, Clone)]
pub(crate) struct PlayerOptions {
    /// Figurine character: Robin, Wren, Finch, Lark, Sparrow, Starling, Oriole, or Thrush.
    #[arg(long)]
    pub(crate) character: Option<Character>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Host a session that bandmates can join during playback.
    StartConductor {
        /// Saved song name (such as hey_jude) or an explicit file path.
        #[arg(long)]
        song: String,

        #[command(flatten)]
        player: PlayerOptions,

        /// When a changed track assignment takes effect during playback.
        #[arg(long, value_enum, default_value = "next-note")]
        schedule: Schedule,
    },

    /// Join a conductor as a bandmate.
    JoinBand {
        #[command(flatten)]
        player: PlayerOptions,
    },

    /// Start or resume playback.
    Play {},

    /// Pause playback at the current position.
    Pause {},

    /// Stop playback and reset to beat zero.
    Stop {},

    /// Ask a running conductor to switch songs.
    ChangeSong {
        /// Song name on the conductor.
        #[arg(long)]
        song: String,
    },
}

impl Args {
    pub(crate) fn start_conductor(
        &self,
        song: &str,
        player: PlayerOptions,
        schedule: Schedule,
    ) -> Result<(), Box<dyn Error>> {
        let path = Args::resolve_song(song);
        let song = Song::read(&path).map_err(|error| format!("Could not load {path}: {error}"))?;

        session::host(
            self.address,
            schedule,
            song,
            player
                .character
                .map(Character::instruments)
                .unwrap_or_default(),
            player.character.map(Character::preferred_family),
            player.character,
        )
    }

    pub(crate) fn join_band(&self, player: PlayerOptions) -> Result<(), Box<dyn Error>> {
        player::join(
            self.address,
            player
                .character
                .map(Character::instruments)
                .unwrap_or_default(),
            player.character.map(Character::preferred_family),
            player.character,
        )
    }

    pub(crate) fn play(&self) -> Result<(), Box<dyn Error>> {
        protocol::transport::Action::Play.request(self.address)
    }
    pub(crate) fn pause(&self) -> Result<(), Box<dyn Error>> {
        protocol::transport::Action::Pause.request(self.address)
    }
    pub(crate) fn stop(&self) -> Result<(), Box<dyn Error>> {
        protocol::transport::Action::Stop.request(self.address)
    }
    pub(crate) fn change_song(&self, song: &str) -> Result<(), Box<dyn Error>> {
        protocol::song_change::request(self.address, song)
    }
    fn resolve_song(argument: &str) -> String {
        let path = std::path::Path::new(&argument);
        if path.file_name() == Some(path.as_os_str()) && path.extension().is_none() {
            Song::default_path(&argument)
        } else {
            argument.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starting_a_conductor_requires_a_song_and_defaults_the_address() {
        let error = Args::try_parse_from(["figurine", "start-conductor"])
            .err()
            .expect("missing song");
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );

        let args =
            Args::try_parse_from(["figurine", "start-conductor", "--song", "dammit"]).unwrap();
        assert!(matches!(args.command, Command::StartConductor { song, .. } if song == "dammit"));
        assert_eq!(args.address.to_string(), DEFAULT_CONDUCTOR);
    }

    #[test]
    fn song_commands_reject_positional_song_names() {
        for args in [
            vec!["figurine", "start-conductor", "hey_jude"],
            vec!["figurine", "change-song", "hey_jude"],
        ] {
            let error = Args::try_parse_from(args)
                .err()
                .expect("positional song accepted");
            assert_eq!(error.kind(), clap::error::ErrorKind::UnknownArgument);
        }
    }

    #[test]
    fn bandmate_can_join_a_remote_conductor() {
        let remote: SocketAddr = "192.168.1.8:9500".parse().unwrap();
        let args = Args::try_parse_from(["figurine", "--address", "192.168.1.8:9500", "join-band"])
            .unwrap();
        assert!(matches!(args.command, Command::JoinBand { .. } if args.address == remote));
    }

    #[test]
    fn change_song_takes_its_own_song_and_optional_address() {
        for (flags, address) in [
            (vec![], "127.0.0.1:9000"),
            (vec!["--address", "192.168.1.8:9500"], "192.168.1.8:9500"),
        ] {
            let args = Args::try_parse_from(["figurine"].into_iter().chain(flags).chain([
                "change-song",
                "--song",
                "hey_jude",
            ]))
            .unwrap();
            assert!(
                matches!(args.command, Command::ChangeSong {song} if song == "hey_jude" && args.address.to_string() == address)
            );
        }
        assert!(Args::try_parse_from(["figurine", "change-song"]).is_err());
    }

    #[test]
    fn resolves_names_and_preserves_explicit_paths() {
        assert_eq!(
            Args::resolve_song("hey_jude".into()),
            Song::default_path("hey_jude")
        );
        for path in [
            "./hey_jude",
            "custom/song.json",
            "local.rustsynth.json",
            "/tmp/song.json",
        ] {
            assert_eq!(Args::resolve_song(path.into()), path);
        }
    }
}
