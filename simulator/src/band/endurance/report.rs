//! Stream JSON Lines so the recorder's memory stays bounded over long runs.
use super::{Band, Result};
use serde_json::json;
use std::{
    process::{self, Command},
    time::Instant,
};

pub(super) struct Report {
    start: Instant,
    peak_rss: u64,
    peak_cpu: f64,
    peak_spread: f64,
    initial_rss: Option<u64>,
    last_rss: u64,
    slow_blocks: u64,
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let result = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).trim().to_string())
}

fn resources() -> Result<(f64, u64)> {
    let stats = output(
        "ps",
        &["-p", &process::id().to_string(), "-o", "pcpu=,rss="],
    )
    .ok_or("ps failed")?;
    let mut fields = stats.split_whitespace();
    let cpu = fields.next().ok_or("missing CPU")?.parse()?;
    let rss = fields.next().ok_or("missing RSS")?.parse()?;
    Ok((cpu, rss))
}

// Use the shortest distance around the loop, even when players straddle beat zero.
fn spread(progress: &[(u64, f64)], beats: u32) -> f64 {
    let length = f64::from(beats);
    let mut max = 0.0_f64;
    for (_, a) in progress {
        for (_, b) in progress {
            let gap = (a - b).abs() % length;
            max = max.max(gap.min(length - gap));
        }
    }
    max
}

impl Report {
    pub fn new(seconds: u64, unrestricted: bool) -> Self {
        println!(
            "{}",
            json!({
                "type":"start","revision":output("git",&["rev-parse","HEAD"]),
                "dirty":output("git",&["status","--porcelain"]).map(|s|!s.is_empty()),
                "os":std::env::consts::OS,"arch":std::env::consts::ARCH,
                "debug":cfg!(debug_assertions),"unrestricted":unrestricted,"soak_seconds":seconds
            })
        );
        Self {
            start: Instant::now(),
            peak_rss: 0,
            peak_cpu: 0.,
            peak_spread: 0.,
            initial_rss: None,
            last_rss: 0,
            slow_blocks: 0,
        }
    }
    pub fn step(&self, label: &str, b: &Band) {
        let elapsed = self.start.elapsed().as_secs_f64();
        eprintln!("{elapsed:7.2}s  {label}");
        println!(
            "{}",
            json!({"type":"step","seconds":elapsed,"step":label,"leader":b.leader,"song":b.song})
        );
    }

    pub fn sample(&mut self, b: &Band, beats: u32) -> Result<Vec<(u64, f64)>> {
        let mut progress = vec![];
        let mut players = vec![];
        self.slow_blocks = 0;
        for slot in &b.slots {
            let device = slot
                .connected_device()
                .ok_or("disconnected during measurement")?;
            let status = device.status().ok_or("no status")?;
            let beat = status.beat_position;
            let (blocks, slow) = device.render_counts();
            self.slow_blocks += slow;
            progress.push((blocks, beat));
            players.push(json!({"id":slot.id,"beat":beat,"blocks":blocks,"slow_blocks":slow,"audio_errors":status.audio_errors}));
        }
        let gap = spread(&progress, beats);
        let (cpu, rss) = resources()?;
        self.initial_rss.get_or_insert(rss);
        self.last_rss = rss;
        self.peak_rss = self.peak_rss.max(rss);
        self.peak_cpu = self.peak_cpu.max(cpu);
        self.peak_spread = self.peak_spread.max(gap);
        println!(
            "{}",
            json!({
                "type":"sample","seconds":self.start.elapsed().as_secs_f64(),"cpu_percent":cpu,
                "rss_kib":rss,"beat_spread":gap,"players":players
            })
        );
        Ok(progress)
    }
    pub fn finish(&self, error: Option<&String>) {
        let delta = self
            .initial_rss
            .map(|rss| self.last_rss as i64 - rss as i64);
        println!(
            "{}",
            json!({
                "type":"summary","passed":error.is_none(),"error":error,
                "elapsed_seconds":self.start.elapsed().as_secs_f64(),"peak_rss_kib":self.peak_rss,
                "rss_change_kib":delta,"peak_cpu_percent":self.peak_cpu,"peak_beat_spread":self.peak_spread,
                "slow_blocks":self.slow_blocks
            })
        );
        eprintln!(
            "{} · peak RSS {} KiB · peak CPU {:.1}% · max spread {:.3} beats · {} slow blocks",
            if error.is_none() { "PASS" } else { "FAIL" },
            self.peak_rss,
            self.peak_cpu,
            self.peak_spread,
            self.slow_blocks
        );
    }
}

#[test]
fn spread_accounts_for_loop_wrap_and_distant_players() {
    assert_eq!(spread(&[(1, 7.875), (1, 0.125)], 8), 0.25);
    assert_eq!(spread(&[(1, 1.), (1, 7.), (1, 3.)], 8), 4.);
}
