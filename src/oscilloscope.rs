use std::sync::{Arc, Mutex, MutexGuard};

/// A short history of the actual mono output, shared with the UI.
#[derive(Clone)]
pub(crate) struct Oscilloscope {
    buffer: Arc<Mutex<SampleBuffer>>,
    sample_count: usize,
    window_ms: usize,
}

struct SampleBuffer {
    samples: Vec<f32>,
    next: usize,
    triggers: Vec<bool>,
}

pub(crate) struct ScopeCapture<'a> {
    buffer: MutexGuard<'a, SampleBuffer>,
}

/// Batches any mono source without allocating or waiting on the UI during capture.
pub(crate) struct ScopeWriter {
    scope: Oscilloscope,
    samples: [f32; crate::config::SCOPE_CAPTURE_BATCH],
    triggers: [bool; crate::config::SCOPE_CAPTURE_BATCH],
    len: usize,
}
impl ScopeWriter {
    pub fn new(scope: Oscilloscope) -> Self {
        Self {
            scope,
            samples: [0.0; crate::config::SCOPE_CAPTURE_BATCH],
            triggers: [false; crate::config::SCOPE_CAPTURE_BATCH],
            len: 0,
        }
    }
    pub fn push(&mut self, sample: f32, trigger: bool) {
        self.samples[self.len] = sample;
        self.triggers[self.len] = trigger;
        self.len += 1;
        if self.len == self.samples.len() {
            self.flush();
        }
    }
    pub fn flush(&mut self) {
        if self.len == 0 {
            return;
        }
        if let Some(mut history) = self.scope.try_capture() {
            for index in 0..self.len {
                history.push(self.samples[index], self.triggers[index]);
            }
        }
        self.len = 0;
    }
}

impl ScopeCapture<'_> {
    pub(crate) fn push(&mut self, sample: f32, trigger: bool) {
        let next = self.buffer.next;
        self.buffer.samples[next] = sample;
        self.buffer.triggers[next] = trigger;
        self.buffer.next = (next + 1) % self.buffer.samples.len();
    }
}

impl Oscilloscope {
    pub(crate) fn new(sample_rate: u32) -> Self {
        Self::with_window(sample_rate, crate::config::SCOPE_WINDOW_MS)
    }

    pub(crate) fn with_window(sample_rate: u32, window_ms: usize) -> Self {
        assert!(
            sample_rate > 0 && window_ms > 0,
            "Oscilloscope sample rate and window must be positive"
        );
        let sample_count = (sample_rate as usize)
            .checked_mul(window_ms)
            .expect("Oscilloscope window too large")
            / 1_000;
        let sample_count = sample_count.max(2);
        let history_count = sample_count
            .checked_mul(2)
            .expect("Oscilloscope history too large");
        Self {
            buffer: Arc::new(Mutex::new(SampleBuffer {
                // Extra history lets a triggered view start earlier without
                // shortening or circularly rotating the displayed waveform.
                samples: vec![0.0; history_count],
                triggers: vec![false; history_count],
                next: 0,
            })),
            sample_count,
            window_ms,
        }
    }

    pub(crate) fn window_ms(&self) -> usize {
        self.window_ms
    }

    pub(crate) fn sample_count(&self) -> usize {
        self.sample_count
    }

    pub(crate) fn try_capture(&self) -> Option<ScopeCapture<'_>> {
        // Audio never waits for drawing; all storage is allocated up front.
        self.buffer
            .try_lock()
            .ok()
            .map(|buffer| ScopeCapture { buffer })
    }

    #[cfg(test)]
    pub(crate) fn capture(&self, output: &[f32], channels: usize) {
        if let Some(mut capture) = self.try_capture() {
            for frame in output.chunks_exact(channels) {
                capture.push(frame[0], false);
            }
        }
    }

    pub(crate) fn snapshot(&self, output: &mut [f32]) {
        assert_eq!(output.len(), self.sample_count);
        if let Ok(buffer) = self.buffer.lock() {
            let history_len = buffer.samples.len();
            // Find the latest trigger that leaves a full configured window after it.
            // With no usable trigger (silence, startup, very low frequencies),
            // fall back to the latest unaligned window.
            let start = (0..=self.sample_count)
                .rev()
                .find(|offset| buffer.triggers[(buffer.next + offset) % history_len])
                .unwrap_or(self.sample_count);
            for (offset, sample) in output.iter_mut().enumerate() {
                *sample = buffer.samples[(buffer.next + start + offset) % history_len];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_windows_and_independent_sources_have_separate_histories() {
        let short = Oscilloscope::with_window(1000, 10);
        let long = Oscilloscope::with_window(1000, 40);
        assert_eq!(short.sample_count(), 10);
        assert_eq!(long.sample_count(), 40);
        assert_eq!(short.window_ms(), 10);
        assert_eq!(long.window_ms(), 40);
        short.capture(&[0.25; 10], 1);
        long.capture(&[0.75; 40], 1);
        let mut a = vec![0.0; 10];
        let mut b = vec![0.0; 40];
        short.snapshot(&mut a);
        long.snapshot(&mut b);
        assert_eq!(a, vec![0.25; 10]);
        assert_eq!(b, vec![0.75; 40]);
    }

    #[test]
    fn history_keeps_latest_frames_in_time_order_and_uses_one_channel() {
        let scope = Oscilloscope::new(160); // Four samples in 25 ms.
        let mut snapshot = vec![0.0; scope.sample_count()];
        scope.capture(&[0.1, 0.1, 0.2, 0.2], 2);
        scope.snapshot(&mut snapshot);
        assert_eq!(snapshot, [0.0, 0.0, 0.1, 0.2]);
        scope.capture(&[0.3, 0.3, 0.4, 0.4, 0.5, 0.5], 2);
        scope.snapshot(&mut snapshot);
        assert_eq!(snapshot, [0.2, 0.3, 0.4, 0.5]);
    }

    #[test]
    fn capture_skips_busy_ui_without_waiting_and_silence_clears_history() {
        let scope = Oscilloscope::new(160);
        let audio_scope = scope.clone();
        let guard = scope.buffer.lock().unwrap();
        // This would deadlock if capture waited on the UI's lock.
        audio_scope.capture(&[1.0; 4], 1);
        drop(guard);
        let mut snapshot = vec![0.0; scope.sample_count()];
        scope.snapshot(&mut snapshot);
        assert_eq!(snapshot, [0.0; 4]);
        audio_scope.capture(&[0.5; 4], 1);
        audio_scope.capture(&[0.0; 4], 1);
        scope.snapshot(&mut snapshot);
        assert_eq!(snapshot, [0.0; 4]);
    }

    #[test]
    fn trigger_selects_a_contiguous_full_window_even_after_history_wraps() {
        let scope = Oscilloscope::new(160);
        {
            let mut capture = scope.try_capture().unwrap();
            for index in 0..12 {
                capture.push(index as f32, index % 3 == 0);
            }
        }
        let mut snapshot = vec![0.0; 4];
        scope.snapshot(&mut snapshot);
        assert_eq!(snapshot, [6.0, 7.0, 8.0, 9.0]);
        // Silence overwrites both the signal and its old trigger markers.
        scope.capture(&[0.0; 8], 1);
        scope.snapshot(&mut snapshot);
        assert_eq!(snapshot, [0.0; 4]);
    }

    #[test]
    fn no_trigger_falls_back_to_the_latest_samples() {
        let scope = Oscilloscope::new(160);
        scope.capture(&[0.1, -0.1, 0.2, -0.2, 0.3], 1);
        let mut snapshot = vec![0.0; 4];
        scope.snapshot(&mut snapshot);
        assert_eq!(snapshot, [-0.1, 0.2, -0.2, 0.3]);
    }
}
