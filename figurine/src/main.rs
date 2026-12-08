mod assignment;
mod assignment_log;
mod bandmate;
mod character;
mod cli;
mod conductor;
mod player;
mod protocol;
mod schedule;
mod session;
mod song_change;
mod transport;

use clap::Parser;
use cli::{Args, Command, resolve_song};
use rust_synth_engine::song::Song;
use std::error::Error;

fn main() {
    if let Err(error) = run() {
        eprintln!("Figurine playback failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    match Args::parse().command {
        Command::StartConductor {
            listen,
            song,
            player,
            schedule,
            log_level,
        } => {
            env_logger::Builder::new().filter_level(log_level).init();
            let path = resolve_song(song);
            let song =
                Song::read(&path).map_err(|error| format!("Could not load {path}: {error}"))?;
            session::host(
                listen,
                schedule,
                song,
                player.instruments(),
                player.preferred_family(),
                player.character,
            )
        }
        Command::JoinBand { address, player } => {
            env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
                .init();
            bandmate::join(
                address,
                player.instruments(),
                player.preferred_family(),
                player.character,
            )
        }
        Command::Play { conductor } => transport::Action::Play.request(conductor),
        Command::Pause { conductor } => transport::Action::Pause.request(conductor),
        Command::Stop { conductor } => transport::Action::Stop.request(conductor),
        Command::ChangeSong { song, conductor } => song_change::request(conductor, &song),
    }
}
