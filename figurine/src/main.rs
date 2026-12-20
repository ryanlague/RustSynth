mod cli;
mod conductor;
mod config;
mod figurine;
mod input;
mod network;
mod player;
mod role;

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
    rust_synth_engine::storage::characters::install()?;
    let args = Args::parse();

    env_logger::Builder::new()
        .filter_level(args.log_level)
        .init();

    let (figurine, role) = args.into_startup().unwrap_or_else(|error| error.exit());
    figurine.run(role)
}
