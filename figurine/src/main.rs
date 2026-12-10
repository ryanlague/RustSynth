mod assignment;
mod assignment_log;
mod character;
mod cli;
mod conductor;
mod fetch;
mod player;
mod protocol;
mod session;

use clap::Parser;
use cli::{Args, Command};
use std::error::Error;

fn main() {
    if let Err(error) = run() {
        eprintln!("Figurine playback failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();

    // Set log level
    env_logger::Builder::new()
        .filter_level(args.log_level)
        .init();

    // Process command
    match args.command {
        Command::StartConductor {
            ref song,
            player,
            schedule,
        } => args.start_conductor(song, player, schedule),
        Command::JoinBand { player } => args.join_band(player),
        Command::Play {} => args.play(),
        Command::Pause {} => args.pause(),
        Command::Stop {} => args.stop(),
        Command::ChangeSong { ref song } => args.change_song(song),
    }
}
