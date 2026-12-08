use crate::character::Character;
use crate::player::PlayerPreset;
use crate::schedule::Schedule;
use clap::{Parser, Subcommand};
use rust_synth_engine::{instrument_set::InstrumentSet, instrument_type::Family, song::Song};
use std::net::SocketAddr;

const DEFAULT_CONDUCTOR: &str = "127.0.0.1:9000";

#[derive(Parser)]
#[command(about = "Run a figurine or control a band session")]
pub(crate) struct Args {
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(clap::Args)]
pub(crate) struct PlayerOptions {
    /// Figurine character: Robin, Wren, Finch, Lark, Sparrow, Starling, Oriole, or Thrush.
    #[arg(long)]
    pub(crate) character: Option<Character>,

    /// Choose a sound preset. Otherwise use the requested character’s sound, or standard if neither is set.
    #[arg(long, value_enum)]
    player_preset: Option<PlayerPreset>,

    /// Override the character’s preferred family for this session: percussion, voices, strings, keys, or synths.
    #[arg(long)]
    prefer: Option<Family>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Host a session that bandmates can join during playback.
    StartConductor {
        /// Minimum log level: off, error, warn, info, debug, or trace.
        #[arg(long, default_value = "info")]
        log_level: log::LevelFilter,

        /// Saved song name (such as hey_jude) or an explicit file path.
        song: String,

        /// Session listener address and port.
        #[arg(long)]
        listen: SocketAddr,

        #[command(flatten)]
        player: PlayerOptions,

        /// When a changed track assignment takes effect during playback.
        #[arg(long, value_enum, default_value = "next-note")]
        schedule: Schedule,
    },

    /// Join a conductor as a bandmate.
    JoinBand {
        /// Conductor address and port.
        #[arg(long, default_value = DEFAULT_CONDUCTOR)]
        address: SocketAddr,

        #[command(flatten)]
        player: PlayerOptions,
    },

    /// Start or resume playback.
    Play {
        /// Conductor address and port.
        #[arg(long, default_value = DEFAULT_CONDUCTOR)]
        conductor: SocketAddr,
    },

    /// Pause playback at the current position.
    Pause {
        /// Conductor address and port.
        #[arg(long, default_value = DEFAULT_CONDUCTOR)]
        conductor: SocketAddr,
    },

    /// Stop playback and reset to beat zero.
    Stop {
        /// Conductor address and port.
        #[arg(long, default_value = DEFAULT_CONDUCTOR)]
        conductor: SocketAddr,
    },

    /// Ask a running conductor to switch songs.
    ChangeSong {
        /// Song name on the conductor.
        song: String,
        /// Conductor address and port.
        #[arg(long, default_value = DEFAULT_CONDUCTOR)]
        conductor: SocketAddr,
    },
}

impl PlayerOptions {
    pub(crate) fn preferred_family(&self) -> Option<Family> {
        self.prefer
            .or_else(|| self.character.map(Character::preferred_family))
    }

    pub(crate) fn instruments(&self) -> InstrumentSet {
        self.player_preset
            .or_else(|| self.character.map(Character::default_preset))
            .map(PlayerPreset::instruments)
            .unwrap_or_default()
    }
}

pub(crate) fn resolve_song(argument: String) -> String {
    let path = std::path::Path::new(&argument);
    if path.file_name() == Some(path.as_os_str()) && path.extension().is_none() {
        Song::default_path(&argument)
    } else {
        argument
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starting_a_conductor_requires_both_song_and_listener() {
        use clap::error::ErrorKind;

        for args in [
            vec!["figurine", "start-conductor", "dammit"],
            vec!["figurine", "start-conductor", "--listen", DEFAULT_CONDUCTOR],
        ] {
            let error = Args::try_parse_from(args).err().expect("missing argument");
            assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
        }
    }

    #[test]
    fn bandmate_can_join_a_remote_conductor() {
        let remote: SocketAddr = "192.168.1.8:9500".parse().unwrap();
        let args = Args::try_parse_from(["figurine", "join-band", "--address", "192.168.1.8:9500"])
            .unwrap();
        assert!(matches!(args.command, Command::JoinBand { address, .. } if address == remote));
    }

    #[test]
    fn change_song_takes_its_own_song_and_optional_conductor() {
        for (flags, address) in [
            (vec![], "127.0.0.1:9000"),
            (vec!["--conductor", "192.168.1.8:9500"], "192.168.1.8:9500"),
        ] {
            let args = Args::try_parse_from(
                ["figurine", "change-song", "hey_jude"]
                    .into_iter()
                    .chain(flags),
            )
            .unwrap();
            assert!(
                matches!(args.command, Command::ChangeSong {song, conductor} if song == "hey_jude" && conductor.to_string() == address)
            );
        }
        assert!(Args::try_parse_from(["figurine", "change-song"]).is_err());
    }

    #[test]
    fn character_defaults_and_explicit_preset_overrides() {
        for (flags, expected) in [
            (vec![], InstrumentSet::Standard),
            (vec!["--character", "Wren"], InstrumentSet::Marimba),
            (vec!["--player-preset", "strings"], InstrumentSet::Strings),
            (
                vec!["--character", "Wren", "--player-preset", "strings"],
                InstrumentSet::Strings,
            ),
        ] {
            let args = Args::try_parse_from(
                [
                    "figurine",
                    "start-conductor",
                    "dammit",
                    "--listen",
                    DEFAULT_CONDUCTOR,
                ]
                .into_iter()
                .chain(flags),
            )
            .unwrap();
            let Command::StartConductor { player, .. } = args.command else {
                panic!("expected start-conductor")
            };
            assert_eq!(player.instruments(), expected);
        }
    }

    #[test]
    fn session_family_and_sound_resolve_independently() {
        for (flags, family, sound) in [
            (vec![], None, InstrumentSet::Standard),
            (
                vec!["--prefer", "keys"],
                Some(Family::Keys),
                InstrumentSet::Standard,
            ),
            (
                vec!["--player-preset", "strings"],
                None,
                InstrumentSet::Strings,
            ),
            (
                vec!["--character", "Wren"],
                Some(Family::Percussion),
                InstrumentSet::Marimba,
            ),
            (
                vec!["--character", "Wren", "--prefer", "voices"],
                Some(Family::Voices),
                InstrumentSet::Marimba,
            ),
            (
                vec!["--character", "Wren", "--player-preset", "mellow"],
                Some(Family::Percussion),
                InstrumentSet::Mellow,
            ),
        ] {
            let args =
                Args::try_parse_from(["figurine", "join-band"].into_iter().chain(flags)).unwrap();
            let Command::JoinBand { address, player } = args.command else {
                panic!("expected join-band")
            };
            assert_eq!(address.to_string(), DEFAULT_CONDUCTOR);
            assert_eq!(player.preferred_family(), family);
            assert_eq!(player.instruments(), sound);
        }
    }

    #[test]
    fn resolves_names_and_preserves_explicit_paths() {
        assert_eq!(
            resolve_song("hey_jude".into()),
            Song::default_path("hey_jude")
        );
        for path in [
            "./hey_jude",
            "custom/song.json",
            "local.rustsynth.json",
            "/tmp/song.json",
        ] {
            assert_eq!(resolve_song(path.into()), path);
        }
    }
}
