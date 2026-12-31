//! Release tooling and the independent device supervisor.
mod bundle;
mod install;
mod peer;
mod runtime;
mod selection;
mod source;
mod state;
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::{path::PathBuf, sync::Arc};

#[derive(Parser)]
struct Args {
    /// Installation root. Device-local configuration lives under .figurine/.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Sign a release with a hex Ed25519 seed supplied via standard input.
    Pack(bundle::Pack),
    /// Print the public key corresponding to a signing seed on standard input.
    PublicKey,
    /// Verify and install the first signed pair from a local directory.
    Provision {
        #[arg(long)]
        from: PathBuf,
    },
    /// Discover releases and stage compatible updates without restarting playback.
    Check {
        #[arg(long)]
        from: Option<PathBuf>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Start the installed figurine and check for updates in the background.
    Run {
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Offer and fetch releases independently, even if the player cannot join.
    Watch,
    /// Verify the active release and unattended startup settings without starting playback.
    VerifyService,
    /// Print local activation and staging metadata.
    Status,
}

fn signing_key() -> Result<ed25519_dalek::SigningKey> {
    let mut input = String::new();
    std::io::stdin()
        .read_line(&mut input)
        .context("read signing seed")?;
    Ok(ed25519_dalek::SigningKey::from_bytes(&bundle::key_bytes(
        &input,
    )?))
}
fn main() -> Result<()> {
    let args = Args::parse();
    let home = || state::Home::open(&args.root);
    match args.command {
        Action::Pack(p) => {
            let signed = bundle::pack(p, &signing_key()?)?;
            println!("Packaged {}", signed.manifest.asset());
        }
        Action::PublicKey => println!("{}", hex::encode(signing_key()?.verifying_key().as_bytes())),
        Action::Provision { from } => {
            runtime::check(&home()?, source::directory(from), runtime::Check::Provision)?
        }
        Action::Check { from, dry_run } => {
            let home = home()?;
            let sources = from.map_or_else(|| source::configured(&home, true), source::directory);
            let mode = if dry_run {
                runtime::Check::Preview
            } else {
                runtime::Check::Stage
            };
            runtime::check(&home, sources, mode)?;
        }
        Action::Watch => runtime::watch(Arc::new(home()?))?,
        Action::Run { args } => runtime::run(Arc::new(home()?), &args)?,
        Action::VerifyService => runtime::verify_service(&home()?)?,
        Action::Status => {
            let home = home()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&home.state()?.report(&home.hardware))?
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
