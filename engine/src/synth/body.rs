//! A shared bank of damped resonances driven by the sum of the voices.
use crate::filter::BandPass;

// Center frequency (Hz) and bandwidth (Hz). A stylized wooden body, not a sampled piano.
const MODES: [(f64, f64); 6] = [
    (93., 14.),
    (148., 19.),
    (223., 24.),
    (349., 34.),
    (548., 55.),
    (895., 90.),
];

#[derive(Default)]
pub(super) struct Body {
    amount: f64,
    rate: u32,
    modes: [BandPass; MODES.len()],
    remaining: u32,
}

impl Body {
    pub fn set_amount(&mut self, percent: u8) {
        self.amount = f64::from(percent) / 100.;
        if percent == 0 {
            self.reset();
        }
    }

    pub fn reset(&mut self) {
        self.remaining = 0;
        for mode in &mut self.modes {
            mode.reset();
        }
    }

    pub fn is_active(&self) -> bool {
        self.remaining > 0
    }

    pub fn process(&mut self, input: f64, rate: u32) -> f64 {
        if self.amount == 0. {
            return input;
        }
        if input.abs() > 1e-12 {
            // Bound the tail so a released player can retire even with a filter enabled.
            self.remaining = rate.div_ceil(4);
        } else if self.is_active() {
            self.remaining -= 1;
        } else {
            return input;
        }
        if self.rate != rate {
            self.rate = rate;
            self.modes = MODES.map(|(hz, width)| BandPass::resonance(hz, width, rate));
        }
        let body: f64 = self.modes.iter_mut().map(|mode| mode.process(input)).sum();
        if !self.is_active() {
            self.reset();
        }
        input + self.amount * body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resonance_rings_then_returns_to_silence_at_each_sample_rate() {
        let mut body = Body::default();
        assert_eq!(body.process(1., 44100), 1.);
        assert!(!body.is_active());
        body.set_amount(24);
        for rate in [8000, 44100, 48000] {
            let peak = body.process(1., rate);
            assert!(peak > 1.);
            assert!(body.process(0., rate).abs() > 1e-5);
            for _ in 1..rate / 4 {
                assert!(body.process(0., rate).is_finite());
            }
            assert!(!body.is_active());
            assert_eq!(body.process(0., rate), 0.);
            assert_eq!(body.process(1., rate), peak);
            body.set_amount(0);
            body.set_amount(24);
            assert_eq!(body.process(0., rate), 0.);
        }
    }
}
