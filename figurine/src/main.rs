mod assignment;
mod assignment_log;
mod character;
mod cli;
mod conductor;
mod player;
mod protocol;
mod session;

use clap::Parser;
use cli::{Args, Command, resolve_song};
use protocol::{song_change, transport};
use rust_synth_engine::song::Song;
use std::error::Error;

fn main() {
    if let Err(error) = run() {
        eprintln!("Figurine playback failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();

    // Conductor address
    let address = args.address;

    // Set log level
    env_logger::Builder::new()
        .filter_level(args.log_level)
        .init();

    // Process command
    match args.command {
        Command::StartConductor {
            song,
            player,
            schedule,
        } => {
            let path = resolve_song(song);
            let song =
                Song::read(&path).map_err(|error| format!("Could not load {path}: {error}"))?;
            session::host(
                address,
                schedule,
                song,
                player.instruments(),
                player.preferred_family(),
                player.character,
            )
        }
        Command::JoinBand { player } => player::join(
            address,
            player.instruments(),
            player.preferred_family(),
            player.character,
        ),
        Command::Play {} => transport::Action::Play.request(address),
        Command::Pause {} => transport::Action::Pause.request(address),
        Command::Stop {} => transport::Action::Stop.request(address),
        Command::ChangeSong { song } => song_change::request(address, &song),
    }
}
