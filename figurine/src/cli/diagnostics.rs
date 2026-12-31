//! Opt-in bench telemetry. File and OS queries stay off the ring and audio threads.
use figurine::status::{FigurineStatus, StatusReporter};
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_secs(1);
const HEADER: &str = "elapsed_s,connection,playback,leader,peak,presses,audio_errors,cpu_s,rss_kib,temperature_c,throttled";

pub(super) fn record(
    path: &Path,
    display: Option<Box<dyn StatusReporter>>,
) -> io::Result<Box<dyn StatusReporter>> {
    let mut file = File::create_new(path)?;
    writeln!(file, "{HEADER}")?;
    let (tx, rx) = mpsc::sync_channel::<Sample>(2);
    let worker = thread::Builder::new()
        .name("bench-log".into())
        .spawn(move || {
            for sample in rx {
                if let Err(e) = sample.write(&mut file) {
                    log::error!("Diagnostics logging stopped: {e}");
                    break;
                }
            }
        })?;
    Ok(Box::new(Recorder {
        display,
        tx: Some(tx),
        worker: Some(worker),
        start: Instant::now(),
        next: Duration::ZERO,
        latest: None,
        presses: 0,
    }))
}

struct Recorder {
    display: Option<Box<dyn StatusReporter>>,
    tx: Option<mpsc::SyncSender<Sample>>,
    worker: Option<thread::JoinHandle<()>>,
    start: Instant,
    next: Duration,
    latest: Option<Sample>,
    presses: u64,
}

impl Recorder {
    fn observe(&mut self, status: &FigurineStatus) {
        self.presses += u64::from(status.presses);
        let peak = self
            .latest
            .as_ref()
            .map_or(0., |s| s.peak)
            .max(status.amplitude);
        let elapsed = self.start.elapsed();
        self.latest = Some(Sample {
            elapsed,
            status: *status,
            peak,
            presses: self.presses,
        });
    }
}

impl StatusReporter for Recorder {
    fn update(&mut self, status: &FigurineStatus) -> io::Result<()> {
        self.observe(status);
        if let Some(tx) = &self.tx
            && self.start.elapsed() >= self.next
            && let Some(sample) = self.latest.take()
        {
            self.next = sample.elapsed + PERIOD;
            match tx.try_send(sample) {
                Ok(()) => (),
                Err(mpsc::TrySendError::Full(sample)) => {
                    self.latest = Some(sample);
                    log::warn!("Skipped diagnostics sample: writer behind");
                }
                Err(mpsc::TrySendError::Disconnected(_)) => self.tx = None,
            }
        }
        if let Some(display) = &mut self.display
            && let Err(e) = display.update(status)
        {
            log::error!("Display stopped: {e}");
            self.display = None;
        }
        Ok(())
    }
    fn power_off(&mut self, status: &FigurineStatus) -> io::Result<()> {
        self.observe(status);
        if let Some(display) = &mut self.display {
            display.power_off(status)?;
        }
        Ok(())
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // Once reporting stops, allow the writer to drain before joining it.
        if let Some(tx) = self.tx.take()
            && let Some(last) = self.latest.take()
        {
            let _ = tx.send(last);
        }
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            log::error!("Diagnostics worker panicked");
        }
    }
}

struct Sample {
    elapsed: Duration,
    status: FigurineStatus,
    peak: f32,
    presses: u64,
}

impl Sample {
    fn write(self, file: &mut impl Write) -> io::Result<()> {
        let s = self.status;
        writeln!(
            file,
            "{:.3},{:?},{:?},{},{:.4},{},{},{}",
            self.elapsed.as_secs_f64(),
            s.connection,
            s.playback,
            s.leader,
            self.peak,
            self.presses,
            s.audio_errors,
            system_metrics()
        )
    }
}

#[cfg(not(target_os = "linux"))]
fn system_metrics() -> String {
    ",,,".into()
}

#[cfg(target_os = "linux")]
fn system_metrics() -> String {
    use nix::time::{ClockId, clock_gettime};
    let cpu = clock_gettime(ClockId::CLOCK_PROCESS_CPUTIME_ID)
        .ok()
        .map(|t| format!("{:.4}", Duration::from(t).as_secs_f64()))
        .unwrap_or_default();
    let process = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let rss = process
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
        .map(|n| n.to_string())
        .unwrap_or_default();
    let temp = std::fs::read_to_string("/sys/class/thermal/thermal_zone0/temp")
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .map(|n| format!("{:.2}", n as f32 / 1000.))
        .unwrap_or_default();
    let flags = std::process::Command::new("timeout")
        .args(["-k", "0.1", "0.5", "vcgencmd", "get_throttled"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|s| u32::from_str_radix(s.trim().strip_prefix("throttled=0x")?, 16).ok())
        .map(|n| format!("0x{n:x}"))
        .unwrap_or_default();
    format!("{cpu},{rss},{temp},{flags}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use figurine::status::{ConnectionState, PlaybackState};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    };

    struct Display(Arc<AtomicUsize>);
    impl StatusReporter for Display {
        fn update(&mut self, _: &FigurineStatus) -> io::Result<()> {
            self.0.fetch_add(1, Relaxed);
            Ok(())
        }
        fn power_off(&mut self, _: &FigurineStatus) -> io::Result<()> {
            self.0.fetch_add(1, Relaxed);
            Ok(())
        }
    }

    #[test]
    fn records_peaks_and_counters_without_stealing_display_events() {
        let path = std::env::temp_dir().join(format!("{}.csv", uuid::Uuid::new_v4()));
        let calls = Arc::new(AtomicUsize::default());
        let mut logger = record(&path, Some(Box::new(Display(calls.clone())))).unwrap();
        assert!(record(&path, None).is_err());
        let mut status = FigurineStatus {
            connection: ConnectionState::Connected,
            playback: PlaybackState::Playing,
            leader: true,
            presses: 1,
            amplitude: 0.,
            audio_errors: 0,
            beat_position: 0.,
            accepted_taps: 0,
            song_at: None,
            button_down: false,
            hold_percent: 0,
            claiming: false,
        };
        logger.update(&status).unwrap();
        status.amplitude = 0.75;
        status.audio_errors = 3;
        logger.update(&status).unwrap();
        status.amplitude = 0.;
        status.presses = 0;
        logger.update(&status).unwrap();
        status.audio_errors = 4;
        logger.power_off(&status).unwrap();
        drop(logger);
        assert_eq!(calls.load(Relaxed), 4);
        let log = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let rows: Vec<_> = log.lines().collect();
        assert_eq!(rows[0], HEADER);
        assert_eq!(rows.len(), 3);
        assert!(rows[2].contains(",Connected,Playing,true,0.7500,2,4,"));
        assert!(rows.iter().all(|row| row.split(',').count() == 11));
    }
}
