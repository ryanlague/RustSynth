use crate::character::Character;
use crate::conductor::Schedule;
use crate::player;
use crate::protocol;
use crate::session;

use clap::{Parser, Subcommand};
use rust_synth_engine::{
    instrument_set::{DrumKit, InstrumentSet, PitchedPreset},
    instrument_type::Family,
    song::Song,
};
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

/// A CLI override for the three pitched roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
enum PlayerPreset {
    Mellow,
    /// Square-wave leads and short plucks.
    Chiptune,
    /// Bell-like plucks with a ringing decay.
    MusicBox,
    /// Bowed leads and pads with picked accompaniment.
    Strings,
    /// Sustained reedy leads and rounded bass.
    ReedOrgan,
    /// Short mallet strikes.
    Marimba,
}

impl PlayerPreset {
    fn pitched(self) -> PitchedPreset {
        match self {
            Self::Mellow => PitchedPreset::Mellow,
            Self::Chiptune => PitchedPreset::Chiptune,
            Self::MusicBox => PitchedPreset::MusicBox,
            Self::Strings => PitchedPreset::Strings,
            Self::ReedOrgan => PitchedPreset::ReedOrgan,
            Self::Marimba => PitchedPreset::Marimba,
        }
    }
}

#[derive(clap::Args, Copy, Clone)]
pub(crate) struct PlayerOptions {
    /// Figurine character: Robin, Wren, Finch, Lark, Sparrow, Starling, Oriole, or Thrush.
    #[arg(long)]
    pub(crate) character: Option<Character>,

    /// Override the sound preset for all pitched roles. Otherwise use the requested character’s sound, or standard if neither is set.
    #[arg(long, value_enum)]
    player_preset: Option<PlayerPreset>,

    /// Drum kit: acoustic, soft, chiptune, toy, room, tight, or mallet.
    #[arg(long)]
    drum_kit: Option<DrumKit>,

    /// Override the character’s preferred family for this session: percussion, voices, strings, keys, or synths.
    #[arg(long)]
    prefer: Option<Family>,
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

impl PlayerOptions {
    pub(crate) fn preferred_family(&self) -> Option<Family> {
        self.prefer
            .or_else(|| self.character.map(Character::preferred_family))
    }

    pub(crate) fn instruments(&self) -> InstrumentSet {
        let mut instruments = self
            .character
            .map(Character::instruments)
            .unwrap_or_default();
        if let Some(preset) = self.player_preset {
            instruments = instruments.with_pitched_preset(preset.pitched());
        }
        if let Some(kit) = self.drum_kit {
            instruments.drums = kit;
        }
        instruments
    }
}

pub(crate) fn resolve_song(argument: &str) -> String {
    let path = std::path::Path::new(&argument);
    if path.file_name() == Some(path.as_os_str()) && path.extension().is_none() {
        Song::default_path(&argument)
    } else {
        argument.to_owned()
    }
}

impl Args {
    pub(crate) fn start_conductor(
        &self,
        song: &str,
        player: PlayerOptions,
        schedule: Schedule,
    ) -> Result<(), Box<dyn Error>> {
        let path = resolve_song(song);
        let song = Song::read(&path).map_err(|error| format!("Could not load {path}: {error}"))?;

        session::host(
            self.address,
            schedule,
            song,
            player.instruments(),
            player.preferred_family(),
            player.character,
        )
    }

    pub(crate) fn join_band(&self, player: PlayerOptions) -> Result<(), Box<dyn Error>> {
        player::join(
            self.address,
            player.instruments(),
            player.preferred_family(),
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
    fn character_defaults_and_explicit_preset_overrides() {
        for (flags, expected) in [
            (vec![], PitchedPreset::Standard),
            (vec!["--character", "Wren"], PitchedPreset::Marimba),
            (vec!["--player-preset", "strings"], PitchedPreset::Strings),
            (
                vec!["--character", "Wren", "--player-preset", "strings"],
                PitchedPreset::Strings,
            ),
        ] {
            let args = Args::try_parse_from(
                ["figurine", "start-conductor", "--song", "dammit"]
                    .into_iter()
                    .chain(flags),
            )
            .unwrap();
            let Command::StartConductor { player, .. } = args.command else {
                panic!("expected start-conductor")
            };
            assert_eq!(player.instruments().lead.preset, expected);
        }
    }

    #[test]
    fn drum_kit_override_is_independent_of_the_pitched_preset() {
        for (flags, drums) in [
            (vec![], DrumKit::Mallet),
            (vec!["--drum-kit", "acoustic"], DrumKit::Acoustic),
        ] {
            let args = Args::try_parse_from(
                [
                    "figurine",
                    "join-band",
                    "--character",
                    "Wren",
                    "--player-preset",
                    "strings",
                ]
                .into_iter()
                .chain(flags),
            )
            .unwrap();
            let Command::JoinBand { player, .. } = args.command else {
                panic!("expected join-band");
            };
            let instruments = player.instruments();
            assert_eq!(instruments.drums, drums);
            assert_eq!(instruments.lead.preset, PitchedPreset::Strings);
            assert_eq!(instruments.chordal.preset, PitchedPreset::Strings);
            assert_eq!(instruments.bass.preset, PitchedPreset::Strings);
            use rust_synth_engine::synth::VoiceMode;
            assert_eq!(instruments.lead.mode, Some(VoiceMode::Monophonic));
            assert_eq!(instruments.chordal.mode, Some(VoiceMode::Polyphonic));
        }
    }

    #[test]
    fn session_family_and_sound_resolve_independently() {
        for (flags, family, sound) in [
            (vec![], None, PitchedPreset::Standard),
            (
                vec!["--prefer", "keys"],
                Some(Family::Keys),
                PitchedPreset::Standard,
            ),
            (
                vec!["--player-preset", "strings"],
                None,
                PitchedPreset::Strings,
            ),
            (
                vec!["--character", "Wren"],
                Some(Family::Percussion),
                PitchedPreset::Marimba,
            ),
            (
                vec!["--character", "Wren", "--prefer", "voices"],
                Some(Family::Voices),
                PitchedPreset::Marimba,
            ),
            (
                vec!["--character", "Wren", "--player-preset", "mellow"],
                Some(Family::Percussion),
                PitchedPreset::Mellow,
            ),
        ] {
            let args =
                Args::try_parse_from(["figurine", "join-band"].into_iter().chain(flags)).unwrap();
            let Command::JoinBand { player } = args.command else {
                panic!("expected join-band")
            };
            assert_eq!(args.address.to_string(), DEFAULT_CONDUCTOR);
            assert_eq!(player.preferred_family(), family);
            assert_eq!(player.instruments().lead.preset, sound);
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
