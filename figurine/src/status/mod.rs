//! Local device feedback. Only the reporting thread calls output drivers.
pub mod ring;
#[cfg(target_os = "linux")]
pub use ring::neopixel;

use crate::input::ButtonEvent;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    Ready,
    Playing,
    Held,
}

#[derive(Clone, Copy, Debug)]
pub struct FigurineStatus {
    pub connection: ConnectionState,
    pub playback: PlaybackState,
    /// Total stream errors since this runtime started, including bursts between frames.
    pub audio_errors: u64,
    pub amplitude: f32,
    pub beat_position: f64,
    /// A newly accepted tap sequence, zero between commands.
    pub accepted_taps: u8,
    /// Local playback deadline for a scheduled song replacement.
    pub song_at: Option<std::time::Instant>,
    pub presses: u8,
    pub button_down: bool,
    pub hold_percent: u8,
    pub claiming: bool,
    pub leader: bool,
}

pub trait StatusReporter: Send {
    /// Called once on a local long-press shutdown, before releasing the output.
    fn power_off(&mut self, _status: &FigurineStatus) -> io::Result<()> {
        Ok(())
    }

    fn update(&mut self, status: &FigurineStatus) -> io::Result<()>;
}

/// Optional display metadata delivered outside the real-time audio callback.
pub trait SessionObserver: Send + Sync {
    fn assignment(&self, song: &engine::song::Song, tracks: &[u8]);
    /// A remote player is waiting for the band to confirm a scheduled change.
    fn handoff_started(&self) {}
    fn transport(
        &self,
        song: &str,
        queued: Option<&str>,
        pending: bool,
        owner: Option<engine::character::Character>,
    );
}

#[derive(Default)]
pub struct TerminalReporter(Option<(ConnectionState, PlaybackState, bool)>);

impl StatusReporter for TerminalReporter {
    fn update(&mut self, status: &FigurineStatus) -> io::Result<()> {
        let state = (status.connection, status.playback, status.leader);
        if self.0 != Some(state) {
            log::info!(
                "Status: {:?} / {:?}{}",
                state.0,
                state.1,
                if status.leader { " / Conductor" } else { "" }
            );
            self.0 = Some(state);
        }
        Ok(())
    }
}

// Each value is independent telemetry, never used to synchronize audio.
#[derive(Default)]
struct Signals {
    connected: AtomicBool,
    audio_error: AtomicBool,
    audio_errors: AtomicU64,
    playing: AtomicBool,
    held: AtomicBool,
    peak: AtomicU32,
    beat: AtomicU64,
    accepted_taps: AtomicU8,
    song_at: std::sync::Mutex<Option<std::time::Instant>>,
    presses: AtomicU8,
    button_down: AtomicBool,
    hold_percent: AtomicU8,
    claiming: AtomicBool,
    leader: AtomicBool,
    powering_off: AtomicBool,
}

impl Signals {
    fn sample(&self) -> FigurineStatus {
        let connection = if self.audio_error.swap(false, Relaxed) {
            ConnectionState::Error
        } else if self.connected.load(Relaxed) {
            ConnectionState::Connected
        } else {
            ConnectionState::Connecting
        };
        let playback = if self.playing.load(Relaxed) {
            PlaybackState::Playing
        } else if self.held.load(Relaxed) {
            PlaybackState::Held
        } else {
            PlaybackState::Ready
        };
        FigurineStatus {
            song_at: *self.song_at.lock().unwrap(),
            accepted_taps: self.accepted_taps.swap(0, Relaxed),
            presses: self.presses.swap(0, Relaxed),
            button_down: self.button_down.load(Relaxed),
            claiming: self.claiming.load(Relaxed),
            leader: self.leader.load(Relaxed),
            hold_percent: self.hold_percent.load(Relaxed),
            connection,
            playback,
            audio_errors: self.audio_errors.load(Relaxed),
            amplitude: f32::from_bits(self.peak.swap(0, Relaxed)),
            beat_position: f64::from_bits(self.beat.load(Relaxed)),
        }
    }
}

/// Disabled by default. No worker, sample scan or heap allocation in that case.
#[derive(Clone, Default)]
pub(crate) struct StatusFeed(Option<Arc<Signals>>);

impl StatusFeed {
    #[cfg(test)]
    pub(crate) fn monitor() -> (Self, impl Fn() -> FigurineStatus) {
        let signals = Arc::new(Signals::default());
        (Self(Some(signals.clone())), move || signals.sample())
    }

    pub fn button_feedback(&self) -> crate::input::ButtonFeedback {
        let signals = self.0.clone();
        Arc::new(move |event| {
            let Some(s) = &signals else { return };
            match event {
                ButtonEvent::DisconnectedTap => {}
                ButtonEvent::Pressed => {
                    s.button_down.store(true, Relaxed);
                    // Count taps even when several arrive between ring updates.
                    s.presses.fetch_add(1, Relaxed);
                }
                ButtonEvent::AcceptedTaps(taps) => s.accepted_taps.store(taps, Relaxed),
                ButtonEvent::Released => s.button_down.store(false, Relaxed),
                ButtonEvent::Hold(percent) | ButtonEvent::Claim(percent) => {
                    s.claiming
                        .store(matches!(event, ButtonEvent::Claim(_)), Relaxed);
                    s.hold_percent.store(percent, Relaxed)
                }
                ButtonEvent::PowerOff => {
                    s.hold_percent.store(100, Relaxed);
                    s.powering_off.store(true, Relaxed);
                }
            }
        })
    }
    // Called on the session thread, never from the audio callback.
    pub fn song_scheduled(&self, delay: Duration) {
        if let Some(s) = &self.0 {
            *s.song_at.lock().unwrap() = std::time::Instant::now().checked_add(delay);
        }
    }

    pub fn leadership(&self, leader: bool) {
        if let Some(s) = &self.0 {
            s.leader.store(leader, Relaxed);
        }
    }
    pub fn connected(&self) {
        if let Some(s) = &self.0 {
            s.connected.store(true, Relaxed);
        }
    }

    pub fn reconnecting(&self) {
        if let Some(s) = &self.0 {
            *s.song_at.lock().unwrap() = None;
            s.leader.store(false, Relaxed);
            s.connected.store(false, Relaxed);
            s.playing.store(false, Relaxed);
            s.held.store(false, Relaxed);
            s.peak.store(0, Relaxed);
            s.beat.store(0, Relaxed);
        }
    }

    pub fn audio_error(&self) {
        if let Some(s) = &self.0 {
            s.audio_errors.fetch_add(1, Relaxed);
            s.audio_error.store(true, Relaxed);
        }
    }

    pub fn rewind(&self) {
        if let Some(s) = &self.0 {
            s.held.store(false, Relaxed);
            s.beat.store(0, Relaxed);
        }
    }
    pub fn hold(&self) {
        if let Some(s) = &self.0 {
            s.held.store(true, Relaxed);
            s.playing.store(false, Relaxed);
            s.peak.store(0, Relaxed);
        }
    }

    pub fn rendered(&self, samples: &[f32], beat: impl FnOnce() -> f64) {
        if let Some(s) = &self.0 {
            let peak = samples
                .iter()
                .fold(0.0_f32, |max, v| max.max(v.abs()))
                .min(1.);
            // Positive IEEE floats have the same bit ordering as unsigned integers.
            s.peak.fetch_max(peak.to_bits(), Relaxed);
            s.beat.store(beat().to_bits(), Relaxed);
            s.playing.store(true, Relaxed);
        }
    }
}

pub(crate) struct Reporting {
    pub feed: StatusFeed,
    stop: mpsc::Sender<()>,
    worker: Option<JoinHandle<()>>,
}

impl Reporting {
    pub fn start(mut reporter: Box<dyn StatusReporter>) -> io::Result<Self> {
        let signals = Arc::new(Signals::default());
        let feed = StatusFeed(Some(signals.clone()));
        let (stop, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("status".into())
            .spawn(move || {
                loop {
                    if let Err(error) = reporter.update(&signals.sample()) {
                        log::error!("Status output stopped: {error}");
                        break;
                    }
                    if !matches!(
                        rx.recv_timeout(crate::config::ring::FRAME_INTERVAL),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        if signals.powering_off.load(Relaxed)
                            && let Err(error) = reporter.power_off(&signals.sample())
                        {
                            log::error!("Status shutdown failed: {error}");
                        }
                        break;
                    }
                }
            })?;
        Ok(Self {
            feed,
            stop,
            worker: Some(worker),
        })
    }
}

impl Drop for Reporting {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            log::error!("Status worker panicked");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_feed_skips_tempo_lookup() {
        StatusFeed::default().rendered(&[], || panic!("unused beat"));
    }

    #[test]
    fn peaks_survive_quiet_blocks_but_do_not_leak_into_reconnections() {
        let (feed, sample) = StatusFeed::monitor();
        assert_eq!(sample().connection, ConnectionState::Connecting);
        feed.connected();
        assert_eq!(sample().playback, PlaybackState::Ready);
        feed.rendered(&[-0.8, 0.25], || 1.5);
        feed.rendered(&[0.1, 0.], || 1.6);
        let snapshot = sample();
        assert_eq!(snapshot.amplitude, 0.8);
        assert_eq!(snapshot.beat_position, 1.6);
        assert_eq!(sample().amplitude, 0.);
        feed.audio_error();
        feed.audio_error();
        assert_eq!(sample().connection, ConnectionState::Error);
        assert_eq!(sample().audio_errors, 2);
        assert_eq!(sample().connection, ConnectionState::Connected);
        feed.hold();
        feed.rendered(&[0.9], || 2.);
        feed.reconnecting();
        let snapshot = sample();
        assert_eq!(snapshot.connection, ConnectionState::Connecting);
        assert_eq!(snapshot.playback, PlaybackState::Ready);
        assert_eq!(snapshot.beat_position, 0.);
        assert_eq!(snapshot.amplitude, 0.);
    }

    #[test]
    fn injected_reporter_receives_status_and_is_released_on_shutdown() {
        struct Capture(mpsc::Sender<FigurineStatus>);
        impl StatusReporter for Capture {
            fn update(&mut self, status: &FigurineStatus) -> io::Result<()> {
                self.0.send(*status).unwrap();
                Ok(())
            }
        }
        let (tx, rx) = mpsc::channel();
        let worker = Reporting::start(Box::new(Capture(tx))).unwrap();
        let first = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(first.connection, ConnectionState::Connecting);
        worker.feed.connected();
        worker.feed.rendered(&[0.5], || 4.);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            let next = rx
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .unwrap();
            if next.playback == PlaybackState::Playing {
                assert_eq!(next.beat_position, 4.);
                break;
            }
        }
        drop(worker);
        assert!(rx.into_iter().all(|s| s.playback == PlaybackState::Playing));
    }
}
