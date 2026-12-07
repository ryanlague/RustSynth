mod assignment;
mod bandmate;
mod conductor;
mod player;
mod protocol;
mod schedule;

use clap::Parser;
use conductor::Conductor;
use player::PreparedPlayer;
use rust_synth_engine::project::Project;
use std::{
    error::Error,
    io::{self, Write},
};

#[derive(Parser)]
#[command(about = "Play a saved RustSynth project")]
struct Args {
    /// Path to a saved project.
    #[arg(required_unless_present = "connect")]
    project: Option<String>,

    /// Requested track IDs, separated by commas.
    #[arg(long, value_delimiter = ',', value_parser = parse_track_id)]
    tracks: Option<Vec<u8>>,

    /// Host a session that bandmates can join during playback.
    #[arg(long, conflicts_with = "tracks")]
    listen: Option<std::net::SocketAddr>,

    /// When a changed assignment takes effect during playback.
    #[arg(long, value_enum, default_value = "next-note")]
    schedule: schedule::Schedule,

    /// Join a conductor and prepare the assigned tracks.
    #[arg(long, conflicts_with_all = ["listen", "project", "tracks"])]
    connect: Option<std::net::SocketAddr>,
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
    let Args {
        project: path,
        tracks,
        listen,
        connect,
        schedule,
    } = Args::parse();

    if let Some(address) = connect {
        return bandmate::join(address);
    }

    let path = path.ok_or("A project path is required for playback or listening")?;

    let project =
        Project::read(&path).map_err(|error| format!("Could not load {path}: {error}"))?;

    if let Some(address) = listen {
        let mut conductor = Conductor::new(address, schedule)?;
        return conductor.host(&project);
    }
    let player = PreparedPlayer::new(&project, tracks.as_deref())?;
    player.play_at(player.now_us());
    let rate = player.sample_rate;
    println!("Playing {path} at {rate} Hz. Press Enter to stop.");
    wait_for_enter()?;
    Ok(())
}

fn wait_for_enter() -> io::Result<()> {
    io::stdout().flush()?;
    io::stdin().read_line(&mut String::new())?;
    Ok(())
}
