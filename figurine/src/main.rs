mod cli;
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
    figurine::installation::load_content()?;
    if std::env::var_os(device::VALIDATE).is_some() {
        figurine::installation::validate_content()?;
        return Ok(());
    }
    let args = Args::parse();
    if args.check_service {
        figurine::installation::validate_content()?;
        return args.validate_service();
    }

    env_logger::Builder::new()
        .filter_level(args.log_level)
        .init();

    let (figurine, role) = args.into_startup().unwrap_or_else(|error| error.exit());
    // Signals also need to cancel startup while Wi-Fi or TCP is unavailable.
    let exit = figurine.exit_callback();
    ctrlc::set_handler(move || exit())?;
    figurine.run(role)
}
