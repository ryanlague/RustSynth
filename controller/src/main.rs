use clap::{Parser, Subcommand};
use controller::{Category, Controller, DEFAULT_CONDUCTOR, Result, Schedule};
use std::net::SocketAddr;

#[derive(Parser)]
#[command(about = "Send a command to a running figurine conductor")]
struct Args {
    /// Conductor address and port.
    #[arg(long, default_value_t = DEFAULT_CONDUCTOR)]
    address: SocketAddr,
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args)]
struct Timing {
    #[arg(long, help = format!(
        "Choose from {}. Defaults to {} for song changes and {} for transport.",
        Schedule::names(), Schedule::DEFAULT_SONG_CHANGE, Schedule::DEFAULT_TRANSPORT
    ))]
    schedule: Option<Schedule>,
}

#[derive(Subcommand)]
enum Command {
    /// Show the current song, playback, network and player IDs.
    Status,
    /// Show installed versions and activation dates on the conductor or the whole band.
    Version {
        #[arg(long)]
        all: bool,
    },
    /// End playback and release the session network on all connected figurines.
    EndSession,
    /// Set master volume, or adjust a single player's relative level.
    Volume {
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
        percent: u8,
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..))]
        id: Option<u8>,
    },
    /// Cap the band master volume.
    VolumeLimit {
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
        percent: u8,
    },
    /// Make a connected player the conductor.
    TransferLeadership {
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..))]
        id: u8,
    },
    /// Schedule a bandmate's departure using its ID from status.
    RemovePlayer {
        #[arg(long, value_parser = clap::value_parser!(u8).range(2..))]
        id: u8,
    },
    /// List songs, characters, sounds, drum-kits, bands or mixers on the conductor.
    List { category: Category },
    /// Start or resume as soon as synchronized, since the beat is held.
    Play(Timing),
    /// Pause and keep the beat for the next play command.
    Pause(Timing),
    /// Stop and rewind to beat zero.
    Stop(Timing),
    /// Switch between playing and paused.
    Toggle(Timing),
    /// Select the next song in alphabetical order.
    NextSong(Timing),
    /// Select the previous song in alphabetical order.
    PreviousSong(Timing),
    /// Scale all written tempos for this session (100 restores the score).
    Tempo {
        #[arg(long)]
        percent: u8,
        #[command(flatten)]
        timing: Timing,
    },
    /// Select a saved song on the conductor.
    ChangeSong {
        #[arg(long)]
        song: String,
        #[command(flatten)]
        timing: Timing,
    },
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Controller: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let args = Args::parse();
    let controller = Controller::new(args.address);
    match args.command {
        Command::Version { all } => {
            println!("{}", controller.version(all)?);
            return Ok(());
        }
        Command::Status => {
            println!("{}", controller.status()?);
            return Ok(());
        }
        Command::EndSession => {
            controller.end_session()?;
            println!("All connected players acknowledged the end of the session.");
            return Ok(());
        }
        Command::Volume { percent, id: None } => controller.volume(percent),
        Command::Volume {
            percent,
            id: Some(id),
        } => controller.player_volume(id, percent),
        Command::VolumeLimit { percent } => controller.volume_limit(percent),
        Command::TransferLeadership { id } => controller.transfer_leadership(id),
        Command::RemovePlayer { id } => {
            controller.remove_player(id)?;
            println!("Departure requested for player {id}.");
            return Ok(());
        }
        Command::List { category } => {
            let names = controller.list(category)?;
            println!("Available {} ({})", category.name(), names.len());
            for name in names {
                println!("  {name}");
            }
            return Ok(());
        }
        Command::Play(timing) => controller.at(timing.schedule).play(),
        Command::Pause(timing) => controller.at(timing.schedule).pause(),
        Command::Stop(timing) => controller.at(timing.schedule).stop(),
        Command::Toggle(timing) => controller.at(timing.schedule).toggle(),
        Command::NextSong(timing) => controller.at(timing.schedule).next_song(),
        Command::PreviousSong(timing) => controller.at(timing.schedule).previous_song(),
        Command::Tempo { percent, timing } => controller.at(timing.schedule).tempo(percent),
        Command::ChangeSong { song, timing } => controller.at(timing.schedule).change_song(&song),
    }?;
    println!("Conductor accepted the command.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removal_requires_a_remote_player_id() {
        for id in ["0", "1", "256"] {
            assert!(Args::try_parse_from(["controller", "remove-player", "--id", id]).is_err());
        }
        let args = Args::try_parse_from(["controller", "remove-player", "--id", "2"]).unwrap();
        assert!(matches!(args.command, Command::RemovePlayer { id: 2 }));
    }

    #[test]
    fn omitted_schedule_leaves_the_default_to_the_controller() {
        let parse = |command| {
            Args::try_parse_from(["controller", command])
                .unwrap()
                .command
        };
        assert!(matches!(
            parse("pause"),
            Command::Pause(Timing { schedule: None })
        ));
        assert!(matches!(
            parse("next-song"),
            Command::NextSong(Timing { schedule: None })
        ));
    }

    #[test]
    fn validates_schedule_options() {
        for command in [
            "change-song",
            "next-song",
            "previous-song",
            "pause",
            "stop",
            "play",
            "toggle",
            "tempo",
        ] {
            let mut args = vec!["controller", command, "--schedule", "next-beat"];
            match command {
                "change-song" => args.extend(["--song", "dammit"]),
                "tempo" => args.extend(["--percent", "80"]),
                _ => {}
            }
            Args::try_parse_from(args).unwrap();
        }
        assert!(
            Args::try_parse_from([
                "controller",
                "set-handoff-policy",
                "--schedule",
                "next-note"
            ])
            .is_err()
        );
        assert!(Args::try_parse_from(["controller", "pause", "--schedule", "unknown"]).is_err());
    }

    #[test]
    fn list_requires_a_known_category() {
        for expected in Category::ALL {
            let args = Args::try_parse_from([
                "controller",
                "--address",
                "192.168.1.86:9000",
                "list",
                expected.name(),
            ])
            .unwrap();
            assert!(matches!(args.command, Command::List { category } if category == expected));
        }
        assert!(Args::try_parse_from(["controller", "list"]).is_err());
        assert!(Args::try_parse_from(["controller", "list", "unknown"]).is_err());
    }

    #[test]
    fn rejects_positional_song() {
        assert!(Args::try_parse_from(["controller", "change-song", "hey_jude"]).is_err());
    }
    #[test]
    fn change_song_takes_its_own_song_and_optional_address() {
        for (flags, address) in [
            (vec![], "127.0.0.1:9000"),
            (vec!["--address", "192.168.1.8:9500"], "192.168.1.8:9500"),
        ] {
            let args = Args::try_parse_from(["controller"].into_iter().chain(flags).chain([
                "change-song",
                "--song",
                "hey_jude",
            ]))
            .unwrap();
            assert!(matches!(args.command, Command::ChangeSong { song, .. } if song == "hey_jude"));
            assert_eq!(args.address, address.parse::<SocketAddr>().unwrap());
        }
        assert!(Args::try_parse_from(["controller", "change-song"]).is_err());
    }
}
