//! The browser stays local even when the band uses the LAN.
mod band;
mod device;
mod network;
mod web;
use band::Band;
use clap::{Parser, ValueEnum};
use engine::character::Character;
use network::Network;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, ValueEnum)]
enum NetworkMode {
    Isolated,
    Existing,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Exercise an isolated one-to-eight-player band and stream JSON Lines.
    Endurance(band::endurance::Options),
}

#[derive(Parser)]
#[command(about = "Run a private or networked band with simulated hardware")]
#[command(args_conflicts_with_subcommands = true)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
    /// Keep this session private or discover figurines on the trusted LAN.
    #[arg(long, value_enum, default_value_t = NetworkMode::Isolated)]
    network: NetworkMode,
    /// Initial song if a simulated figurine starts the band.
    #[arg(long)]
    song: Option<String>,
    /// Allow all characters to conduct any song.
    #[arg(long)]
    unrestricted: bool,
    #[arg(long, default_value = "Robin")]
    character: Character,
    /// Repeat for each bandmate to power on at startup.
    #[arg(long)]
    bandmate: Vec<Character>,
    /// Render on a software clock without opening speakers.
    #[arg(long)]
    silent: bool,
    /// Browser port. Zero selects an available port.
    #[arg(long, default_value_t = 8787)]
    port: u16,
}

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    engine::storage::characters::install()?;
    let args = Args::parse();
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,figurine::runtime::bandmate=error"),
    )
    .init();
    if let Some(Command::Endurance(options)) = args.command {
        return band::endurance::run(options).map_err(Into::into);
    }
    let server = tiny_http::Server::http(("127.0.0.1", args.port)).map_err(|error| {
        format!("Cannot start simulator on 127.0.0.1:{} ({error}). Use --port 0 to choose an available port.", args.port)
    })?;
    let origin = format!("http://{}", server.server_addr());
    let stop = Arc::new(AtomicBool::new(false));
    let exit = stop.clone();
    ctrlc::set_handler(move || exit.store(true, Ordering::Relaxed))?;
    let network = match args.network {
        NetworkMode::Isolated => Network::isolated()?,
        NetworkMode::Existing => Network::Existing,
    };
    eprintln!("Network · {}", network.label());
    let song = figurine::initial_song(args.character, args.song, args.unrestricted)?;
    let mut band = Band::new(
        song,
        args.character,
        args.silent,
        network,
        args.unrestricted,
        (args.port != 0)
            .then(|| std::path::PathBuf::from(format!(".figurine/simulator-{}", args.port))),
    )?;
    for character in args.bandmate {
        band.add_bandmate(character, true)?;
    }
    eprintln!("Bandmates simulator · {origin}/  (Ctrl+C to exit)");
    while !stop.load(Ordering::Relaxed) {
        band.tick();
        if let Some(request) = server.recv_timeout(Duration::from_millis(25))? {
            web::serve(request, &origin, &mut band);
        }
    }
    Ok(())
}
