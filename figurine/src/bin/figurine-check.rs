//! Standalone bench checks. No character library, Wi-Fi setup or running band needed.
use clap::{Parser, ValueEnum};
use figurine::{
    output::{AudioOutput, Result, Speakers},
    preferences::Preferences,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, ValueEnum)]
enum Check {
    /// Inspect the default output without playing a sound.
    Output,
    /// Play a short, low-level test tone through the default output.
    Speaker,
    /// Observe physical button edges and gestures until Ctrl-C.
    Button,
    /// Walk the physical light ring in red, green and blue.
    Ring,
    /// Request read-only session status from a conductor.
    Network,
}

#[derive(Parser)]
#[command(about = "Check one figurine component in isolation")]
struct Args {
    #[arg(long, value_enum)]
    test: Check,
    /// Hardware definition for standalone GPIO and SPI tests.
    #[arg(long)]
    hardware: Option<String>,
    /// Conductor for the network check.
    #[arg(long, default_value_t=controller::DEFAULT_CONDUCTOR)]
    address: std::net::SocketAddr,
    /// Use the same settings as the figurine for speaker volume.
    #[arg(long)]
    preferences: Option<PathBuf>,
    /// Use a standalone volume file instead of the saved volume.
    #[arg(long)]
    volume_file: Option<PathBuf>,
}

fn main() -> Result<()> {
    env_logger::Builder::new()
        .filter_level(log::LevelFilter::Info)
        .init();
    let args = Args::parse();
    figurine::installation::configure(args.hardware.as_deref())?;
    let stop = Arc::new(AtomicBool::default());
    let signal = stop.clone();
    ctrlc::set_handler(move || signal.store(true, Relaxed))?;
    match args.test {
        Check::Output | Check::Speaker => {
            let output = Speakers::open()?;
            println!(
                "Default output · {} Hz · {} channels",
                output.sample_rate(),
                output.channels()
            );
            if matches!(args.test, Check::Speaker) {
                let gain = Preferences::open(args.preferences, args.volume_file)?
                    .levels()
                    .gain();
                speaker(output, gain, &stop)?;
            }
        }
        Check::Network => println!("{}", controller::Controller::new(args.address).status()?),
        #[cfg(target_os = "linux")]
        Check::Button => figurine::input::check_button(&stop)?,
        #[cfg(target_os = "linux")]
        Check::Ring => figurine::status::ring::check_ring(&stop)?,
        #[cfg(not(target_os = "linux"))]
        Check::Button | Check::Ring => {
            return Err("Button and ring checks require Linux GPIO or SPI".into());
        }
    }
    Ok(())
}

const TONE_HZ: f32 = 440.;
const PEAK: f32 = 0.04;

fn tone(index: u32, rate: u32) -> f32 {
    if index >= rate {
        return 0.;
    }
    let fade = (rate / 50).max(1);
    let envelope = index.min(rate - 1 - index).min(fade) as f32 / fade as f32;
    PEAK * envelope * (std::f32::consts::TAU * TONE_HZ * index as f32 / rate as f32).sin()
}

fn speaker(output: Box<dyn AudioOutput>, gain: f32, stop: &AtomicBool) -> Result<()> {
    if gain == 0. {
        return Err("Saved volume is muted".into());
    }
    let channels = output.channels();
    let rate = output.sample_rate();
    if channels == 0 || rate == 0 {
        return Err("Invalid audio configuration".into());
    }
    let failed = Arc::new(AtomicBool::default());
    let error = failed.clone();
    let done = Arc::new(AtomicBool::default());
    let rendered = done.clone();
    let mut index = 0u32;
    let _stream = output.start(
        Box::new(move |samples, _| {
            for frame in samples.chunks_exact_mut(channels) {
                frame.fill(gain * tone(index, rate));
                index = index.saturating_add(1);
            }
            // Render a further half second of silence to let the device drain.
            if index >= rate + rate / 2 {
                rendered.store(true, Relaxed);
            }
        }),
        Arc::new(move || error.store(true, Relaxed)),
    )?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done.load(Relaxed) && !failed.load(Relaxed) && !stop.load(Relaxed) {
        if Instant::now() >= deadline {
            return Err("Audio callback stalled".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if failed.load(Relaxed) {
        return Err("Audio stream reported an error".into());
    }
    if done.load(Relaxed) {
        println!("Tone rendered. Confirm by ear that the speaker sounded clear.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tone_fades_to_silence_and_stays_bounded() {
        for rate in [44100, 48000] {
            let peak = (0..rate).map(|i| tone(i, rate).abs()).fold(0_f32, f32::max);
            assert!((0.039..=PEAK).contains(&peak));
            for i in [0, rate - 1, rate, rate * 2] {
                assert_eq!(tone(i, rate), 0.);
            }
        }
    }
}
