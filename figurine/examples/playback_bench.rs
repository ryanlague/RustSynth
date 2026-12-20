//! Offline figurine workload. Run in release mode from the workspace root.
use clap::Parser;
use rust_synth_engine::{
    config::LIVE_SAMPLE_RATE,
    mixer::MixerConfig,
    storage::{characters, songs},
};
use std::{error::Error, hint::black_box, time::Instant};

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "hey_jude")]
    song: String,
    #[arg(long, default_value = "Linnet")]
    character: String,
    /// Comma-separated track IDs. Defaults to all playable tracks.
    #[arg(long, value_delimiter = ',')]
    tracks: Vec<u8>,
    #[arg(long, default_value_t = LIVE_SAMPLE_RATE, value_parser = clap::value_parser!(u32).range(8000..=192000))]
    rate: u32,
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=3600))]
    seconds: u32,
}

#[cfg(unix)]
fn usage() -> nix::Result<(f64, f64)> {
    use nix::sys::{
        resource::{UsageWho, getrusage},
        time::TimeValLike,
    };
    let usage = getrusage(UsageWho::RUSAGE_SELF)?;
    let micros = (usage.user_time() + usage.system_time()).num_microseconds();
    let units_per_mib = if cfg!(target_vendor = "apple") {
        1048576.0
    } else {
        1024.0
    };
    Ok((micros as f64 / 1e6, usage.max_rss() as f64 / units_per_mib))
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = Args::parse();
    let song = songs::get(&args.song)?;
    let profile = characters::get(&args.character)?;
    if args.tracks.is_empty() {
        args.tracks = song.playable_tracks().map(|t| t.id).collect();
    }
    if args.tracks.is_empty() {
        return Err("No playable tracks".into());
    }
    let mut engine = song.prepare_playback(&args.tracks, args.rate, profile.instruments)?;
    engine.configure_outputs(2, MixerConfig::for_device(2))?;
    engine.start_at_beat(0.0);
    let mut frame = [0.0; 2];
    #[cfg(unix)]
    let (cpu_start, _) = usage()?;
    let start = Instant::now();
    for _ in 0..args.rate * args.seconds {
        engine.next_frame(&mut frame);
        black_box(frame);
    }
    let elapsed = start.elapsed().as_secs_f64();
    #[cfg(unix)]
    let (cpu_end, peak) = usage()?;
    println!(
        "{} · {} · tracks {:?} · {} Hz · {} s stereo",
        args.song, profile.name, args.tracks, args.rate, args.seconds
    );
    println!(
        "Render time {elapsed:.3} s · {:.1}× real time",
        f64::from(args.seconds) / elapsed
    );
    #[cfg(unix)]
    {
        let cpu = cpu_end - cpu_start;
        println!(
            "Render CPU {cpu:.3} s · {:.2}% of one core at real time",
            100.0 * cpu / f64::from(args.seconds)
        );
        println!("Peak process RSS {peak:.2} MiB");
    }
    Ok(())
}
