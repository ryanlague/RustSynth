//! Editor keyboard and short transitions between prepared sounds.
use crate::{input::InputKind, keyboard::KeyEvent, live_engine::Instrument};

pub(crate) struct Fade<T> {
    old: Option<T>,
    remaining: u32,
    length: u32,
}

impl<T> Default for Fade<T> {
    fn default() -> Self {
        Self {
            old: None,
            remaining: 0,
            length: 0,
        }
    }
}

impl<T> Fade<T> {
    // Keep the old renderer until the UI can reclaim it outside the callback.
    pub fn begin(&mut self, old: Option<T>, rate: u32) -> Option<T> {
        self.length = (rate / 100).max(1); // 10 ms
        self.remaining = if old.is_some() { self.length } else { 0 };
        std::mem::replace(&mut self.old, old)
    }

    pub fn blend(&mut self, new: f32, render: impl FnOnce(&mut T) -> f32) -> f32 {
        if self.remaining == 0 {
            return new;
        }
        let previous = render(self.old.as_mut().unwrap());
        let weight = self.remaining as f32 / self.length as f32;
        self.remaining -= 1;
        new + (previous - new) * weight
    }
}

#[derive(Default)]
pub(crate) struct Monitor {
    instrument: Option<Box<Instrument>>,
    fade: Fade<Box<Instrument>>,
}

#[derive(Default)]
pub(crate) struct KeyboardInbox {
    replacement: Option<Option<Box<Instrument>>>,
    retired: Option<Box<Instrument>>,
    events: Vec<KeyEvent>,
}

impl KeyboardInbox {
    pub fn replace(
        &mut self,
        instrument: Option<Box<Instrument>>,
        held: impl Iterator<Item = KeyEvent>,
    ) {
        self.replacement = Some(instrument);
        self.retired = None;
        self.events.clear();
        self.events.extend(held);
    }

    pub fn push(&mut self, event: KeyEvent) {
        self.events.push(event);
    }

    pub fn apply(&mut self, monitor: &mut Monitor, rate: u32) {
        if let Some(new) = self.replacement.take() {
            let previous = std::mem::replace(&mut monitor.instrument, new);
            self.retired = monitor.fade.begin(previous, rate);
        }
        for event in self.events.drain(..) {
            let Some(instrument) = &mut monitor.instrument else {
                continue;
            };
            let key = |kind, id| {
                u16::from(id)
                    + if kind == InputKind::LowerKeys {
                        crate::config::NOTE_ID_COUNT as u16
                    } else {
                        0
                    }
            };
            match event {
                KeyEvent::On { kind, id, pitch } => instrument.press(key(kind, id), pitch, rate),
                KeyEvent::Off { kind, id } => instrument.release(key(kind, id), rate),
            }
        }
    }
}

impl Monitor {
    pub fn sample(&mut self, rate: u32) -> f32 {
        let current = self
            .instrument
            .as_mut()
            .map_or(0., |i| i.keyboard_sample(rate));
        self.fade.blend(current, |i| i.keyboard_sample(rate))
    }
}

/// Linked stereo gain keeps a loud preview from moving the stereo image.
pub(crate) struct Limiter {
    gain: f32,
    warning_frames: u32,
    release: f32,
}

impl Limiter {
    pub fn new(rate: u32) -> Self {
        Self {
            gain: 1.,
            warning_frames: 0,
            release: 1. / (0.05 * rate as f32),
        }
    }

    pub fn warning(&self) -> bool {
        self.warning_frames > 0
    }

    pub fn mix(&mut self, channels: &mut [f32], extra: f32, rate: u32) {
        const KNEE: f32 = 0.9;
        let mut peak = 0_f32;
        for sample in channels.iter_mut() {
            *sample += extra;
            peak = peak.max(sample.abs());
        }
        self.warning_frames = if peak > 1. {
            rate
        } else {
            self.warning_frames.saturating_sub(1)
        };
        // Unity below the knee, then approach full scale smoothly. Attack
        // immediately and recover over time to avoid chopping off wave peaks.
        let target = if peak > KNEE {
            let over = peak - KNEE;
            (KNEE + over / (1. + over / (1. - KNEE))) / peak
        } else {
            1.
        };
        self.gain = (self.gain + (1. - self.gain) * self.release).min(target);
        for sample in channels {
            *sample *= self.gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiting_preserves_stereo_balance_and_recovers_after_overload() {
        let mut limiter = Limiter::new(8000);
        let mut quiet = [0.1, -0.5];
        limiter.mix(&mut quiet, 0., 8000);
        assert_eq!(quiet, [0.1, -0.5]);
        let mut loud = [1., 0.];
        limiter.mix(&mut loud, 1., 8000);
        assert!(loud[0] < 1. && loud[0] > 0.9);
        assert_eq!(loud[0], loud[1] * 2.);
        assert!(limiter.warning());
        for _ in 0..8000 {
            limiter.mix(&mut [0.], 0., 8000);
        }
        assert!(!limiter.warning());
        let mut mono = [-0.5];
        limiter.mix(&mut mono, 0., 8000);
        assert!((mono[0] + 0.5).abs() < 0.0001);
        limiter.mix(&mut mono, -1., 8000);
        assert!(mono[0] >= -1.);
    }

    #[test]
    fn transition_blends_for_ten_milliseconds_then_stops_rendering_the_old_sound() {
        let mut fade = Fade::default();
        fade.begin(Some(1.), 8000);
        for frame in 0..80 {
            assert_eq!(fade.blend(0., |old| *old), (80 - frame) as f32 / 80.);
        }
        assert_eq!(fade.blend(0.5, |_| unreachable!()), 0.5);
    }

    #[test]
    fn held_keys_survive_replacement_and_release_on_the_new_sound() {
        let mut inbox = KeyboardInbox::default();
        let mut monitor = Monitor::default();
        let kind = InputKind::UpperKeys;
        let key = KeyEvent::On {
            kind,
            id: 60,
            pitch: 72,
        };
        for preset in crate::presets::synth_presets().iter().take(2) {
            inbox.replace(
                Some(Instrument::new(1, preset.settings)),
                std::iter::once(key),
            );
            inbox.apply(&mut monitor, 8000);
            for _ in 0..80 {
                monitor.sample(8000);
            }
            assert!((0..800).any(|_| monitor.sample(8000).abs() > 0.001));
        }
        inbox.push(KeyEvent::Off { kind, id: 60 });
        inbox.apply(&mut monitor, 8000);
        for _ in 0..32000 {
            monitor.sample(8000);
        }
        assert!((0..80).all(|_| monitor.sample(8000) == 0.));
    }
}
