mod assignment;
mod assignment_log;
mod bandmate;
mod character;
mod conductor;
mod player;
mod protocol;
mod schedule;
mod session;
mod song_change;

use character::Character;
use clap::{Parser, Subcommand};
use player::{PlayerPreset, PreparedPlayer};
use rust_synth_engine::{instrument_set::InstrumentSet, instrument_type::Family, project::Project};
use std::{
    error::Error,
    io::{self, Write},
};

#[derive(Parser)]
#[command(
    about = "Play a saved RustSynth project",
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true
)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,

    /// Saved project name (such as hey_jude) or an explicit file path.
    #[arg(required_unless_present = "connect")]
    project: Option<String>,

    /// Figurine character: Robin, Wren, Finch, Lark, Sparrow, Starling, Oriole, or Thrush.
    #[arg(long)]
    character: Option<Character>,

    /// Choose a sound preset. Otherwise use the requested character’s sound, or standard if neither is set.
    #[arg(long, value_enum)]
    player_preset: Option<PlayerPreset>,

    /// Override the character’s preferred family for this session: percussion, voices, strings, keys, or synths.
    #[arg(long)]
    prefer: Option<Family>,

    /// Requested track IDs, separated by commas.
    #[arg(long, value_delimiter = ',', value_parser = parse_track_id)]
    tracks: Option<Vec<u8>>,

    /// Host a session that bandmates can join during playback.
    #[arg(long, conflicts_with = "tracks")]
    listen: Option<std::net::SocketAddr>,

    /// When a changed assignment takes effect during playback.
    #[arg(long, value_enum, default_value = "next-note")]
    schedule: schedule::Schedule,

    /// Ask a running conductor at this address to load the named project.
    #[arg(long, hide = true, conflicts_with_all = ["listen", "connect", "tracks", "prefer", "character", "player_preset", "schedule"])]
    change_song: Option<std::net::SocketAddr>,

    /// Join a conductor and prepare the assigned tracks.
    #[arg(long, conflicts_with_all = ["listen", "project", "tracks"])]
    connect: Option<std::net::SocketAddr>,
}

#[derive(Subcommand)]
enum Command {
    /// Ask a running conductor to switch songs.
    ChangeSong {
        /// Project name on the conductor.
        song: String,
        /// Conductor address and port.
        #[arg(long, default_value = "127.0.0.1:9000")]
        conductor: std::net::SocketAddr,
    },
}

impl Args {
    fn preferred_family(&self) -> Option<Family> {
        self.prefer
            .or_else(|| self.character.map(Character::preferred_family))
    }

    fn instruments(&self) -> InstrumentSet {
        self.player_preset
            .or_else(|| self.character.map(Character::default_preset))
            .map(PlayerPreset::instruments)
            .unwrap_or_default()
    }
}

fn parse_track_id(value: &str) -> Result<u8, std::num::ParseIntError> {
    value.trim().parse()
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Figurine playback failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    if let Some(Command::ChangeSong { song, conductor }) = &args.command {
        return song_change::request(*conductor, song);
    }
    let instruments = args.instruments();
    let family = args.preferred_family();
    let Args {
        project,
        command: _,
        player_preset: _,
        character,
        prefer,
        tracks,
        listen,
        connect,
        schedule,
        change_song,
    } = args;

    if let Some(address) = change_song {
        return song_change::request(
            address,
            project.as_deref().ok_or("A song name is required")?,
        );
    }

    if let Some(address) = connect {
        return bandmate::join(address, instruments, family, character);
    }

    let path =
        resolve_project(project.ok_or("A project name is required for playback or listening")?);

    let project =
        Project::read(&path).map_err(|error| format!("Could not load {path}: {error}"))?;

    if let Some(address) = listen {
        return session::host(address, schedule, project, instruments, family, character);
    }
    if prefer.is_some() {
        return Err("--prefer requires --listen or --connect".into());
    }
    let character = character.unwrap_or_else(|| Character::for_player(session::HOST_PLAYER_ID));
    let player = PreparedPlayer::new(&project, tracks.as_deref(), instruments)?;
    player.play_at(player.now_us());
    let rate = player.sample_rate;
    println!("{character} playing {path} at {rate} Hz. Press Enter to stop.");
    wait_for_enter()?;
    Ok(())
}

fn resolve_project(argument: String) -> String {
    let path = std::path::Path::new(&argument);
    if path.file_name() == Some(path.as_os_str()) && path.extension().is_none() {
        Project::default_path(&argument)
    } else {
        argument
    }
}

fn wait_for_enter() -> io::Result<()> {
    io::stdout().flush()?;
    io::stdin().read_line(&mut String::new())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert!(args.project.is_none());
            assert!(
                matches!(args.command, Some(Command::ChangeSong {song, conductor}) if song == "hey_jude" && conductor.to_string() == address)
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
            let args =
                Args::try_parse_from(["figurine", "dammit"].into_iter().chain(flags)).unwrap();
            assert_eq!(args.instruments(), expected);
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
            let args = Args::try_parse_from(
                ["figurine", "--connect", "127.0.0.1:9000"]
                    .into_iter()
                    .chain(flags),
            )
            .unwrap();
            assert_eq!(args.preferred_family(), family);
            assert_eq!(args.instruments(), sound);
        }
    }

    #[test]
    fn resolves_names_and_preserves_explicit_paths() {
        assert_eq!(
            resolve_project("hey_jude".into()),
            Project::default_path("hey_jude")
        );
        for path in [
            "./hey_jude",
            "custom/song.json",
            "local.rustsynth.json",
            "/tmp/song.json",
        ] {
            assert_eq!(resolve_project(path.into()), path);
        }
    }
}
