//! Start one figurine with the requested role and controls.
mod cli;
mod conductor;
mod config;
mod input;
mod network;
mod player;
mod runtime;
mod status;

use clap::Parser;
use cli::Args;
use std::error::Error;

fn main() {
    if let Err(error) = run() {
        eprintln!("Figurine playback failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    engine::storage::characters::install()?;
    let args = Args::parse();

    env_logger::Builder::new()
        .filter_level(args.log_level)
        .init();

    let (figurine, role) = args.into_startup().unwrap_or_else(|error| error.exit());
    // Signals also need to cancel startup while Wi-Fi or TCP is unavailable.
    let exit = figurine.exit_callback();
    ctrlc::set_handler(move || exit())?;
    figurine.run(role)
}
