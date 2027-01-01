//! Drive real rendering from a monotonic clock without opening a sound device.
use figurine::output::{AudioOutput, PlaybackClock, Render, Result, StreamError};
use std::{
    sync::mpsc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
pub(super) const BLOCK: Duration = Duration::from_millis(10);
pub(super) struct SilentClock {
    start: Instant,
    stop: mpsc::Sender<()>,
    worker: Option<JoinHandle<()>>,
}
pub struct Silent;
impl AudioOutput for Silent {
    fn channels(&self) -> usize {
        2
    }
    fn sample_rate(&self) -> u32 {
        48000
    }
    fn start(
        self: Box<Self>,
        mut render: Render,
        _: StreamError,
    ) -> Result<Box<dyn PlaybackClock>> {
        let start = Instant::now();
        let (stop, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("silent-audio".into())
            .spawn(move || {
                // One stereo block is 10 ms at 48 kHz.
                let mut frames = [0.; 960];
                let mut time = Duration::ZERO;
                loop {
                    render(&mut frames, time.as_nanos());
                    time += BLOCK;
                    if !matches!(
                        rx.recv_timeout(time.saturating_sub(start.elapsed())),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })?;
        Ok(Box::new(SilentClock {
            start,
            stop,
            worker: Some(worker),
        }))
    }
}
impl PlaybackClock for SilentClock {
    fn now_us(&self) -> u64 {
        self.start.elapsed().as_micros() as u64
    }
}
impl Drop for SilentClock {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
