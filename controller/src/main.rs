use clap::{Parser, Subcommand};
use controller::DEFAULT_CONDUCTOR;
use controller::{Controller, Result};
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

#[derive(Subcommand)]
enum Command {
    /// Start or resume playback.
    Play,
    /// Pause at the current beat.
    Pause,
    /// Stop and rewind to beat zero.
    Stop,
    /// Switch between playing and paused.
    Toggle,
    /// Select the next song in alphabetical order.
    NextSong,
    /// Select the previous song in alphabetical order.
    PreviousSong,
    /// Scale all written tempos for this session (100 restores the score).
    Tempo {
        #[arg(long)]
        percent: u8,
    },
    /// Select a saved song on the conductor.
    ChangeSong {
        #[arg(long)]
        song: String,
    },
}

fn main() -> Result<()> {
    let args = Args::parse();
    let controller = Controller::new(args.address);
    match args.command {
        Command::Play => controller.play(),
        Command::Pause => controller.pause(),
        Command::Stop => controller.stop(),
        Command::Toggle => controller.toggle(),
        Command::NextSong => controller.next_song(),
        Command::PreviousSong => controller.previous_song(),
        Command::Tempo { percent } => controller.tempo(percent),
        Command::ChangeSong { song } => controller.change_song(&song),
    }?;
    println!("Conductor accepted the command.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
                matches!(args.command, Command::ChangeSong {song} if song == "hey_jude" && args.address.to_string() == address)
            );
        }
        assert!(Args::try_parse_from(["controller", "change-song"]).is_err());
    }
}
