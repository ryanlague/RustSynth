use clap::{Parser, Subcommand};
use controller::{Category, Controller, DEFAULT_CONDUCTOR, Result, Schedule};
use std::net::SocketAddr;

#[derive(Parser)]
#[command(about = "Send a command to a running figurine conductor")]
struct Args {
    /// Conductor address and port.
    #[arg(long, default_value = DEFAULT_CONDUCTOR)]
    address: SocketAddr,
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args)]
struct Timing {
    /// immediate, next-note, next-beat or loop-boundary
    #[arg(long, default_value_t = Schedule::DEFAULT_TRANSPORT)]
    schedule: Schedule,
}

#[derive(clap::Args)]
struct SongTiming {
    /// immediate, next-note, next-beat or loop-boundary
    #[arg(long, default_value_t = Schedule::DEFAULT_SONG_CHANGE)]
    schedule: Schedule,
}

#[derive(Subcommand)]
enum Command {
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
    NextSong(SongTiming),
    /// Select the previous song in alphabetical order.
    PreviousSong(SongTiming),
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
        timing: SongTiming,
    },
    /// Choose when players join and leave during this session.
    SetHandoffPolicy {
        /// immediate, next-note, next-beat or loop-boundary
        #[arg(long)]
        schedule: Schedule,
    },
}

fn main() -> Result<()> {
    let args = Args::parse();
    let controller = Controller::new(args.address);
    match args.command {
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
        Command::SetHandoffPolicy { schedule } => controller.set_handoff_policy(schedule),
    }?;
    println!("Conductor accepted the command.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timing_defaults_depend_on_the_command() {
        let parse = |command| {
            Args::try_parse_from(["controller", command])
                .unwrap()
                .command
        };
        assert!(matches!(
            parse("pause"),
            Command::Pause(Timing {
                schedule: Schedule::Immediate
            })
        ));
        assert!(matches!(
            parse("next-song"),
            Command::NextSong(SongTiming {
                schedule: Schedule::LoopBoundary
            })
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
            "set-handoff-policy",
        ] {
            let mut args = vec!["controller", command, "--schedule", "next-beat"];
            match command {
                "change-song" => args.extend(["--song", "dammit"]),
                "tempo" => args.extend(["--percent", "80"]),
                _ => {}
            }
            Args::try_parse_from(args).unwrap();
        }
        assert!(Args::try_parse_from(["controller", "set-handoff-policy"]).is_err());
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
            assert!(matches!(args.command,Command::List{category} if category==expected));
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
            assert!(
                matches!(args.command, Command::ChangeSong {song,..} if song == "hey_jude" && args.address.to_string() == address)
            );
        }
        assert!(Args::try_parse_from(["controller", "change-song"]).is_err());
    }
}
