use crate::audio_error::AudioError;

/// A unity-peak band-pass biquad. Noise uses Q = 1, body modes use narrower bands.
/// Coefficients: https://www.w3.org/TR/audio-eq-cookbook/ (RBJ).
#[derive(Default)]
pub(crate) struct BandPass {
    frequency: f64,
    sample_rate: u32,
    b0: f64,
    a1: f64,
    a2: f64,
    delay1: f64,
    delay2: f64,
}

impl BandPass {
    // Keep noise and resonance filters below 90% of the Nyquist frequency.
    fn upper_limit_hz(rate: u32) -> f64 {
        f64::from(rate) * 0.45
    }

    /// Invalid parameters leave coefficients and filter history unchanged.
    pub(crate) fn tune(&mut self, frequency: f64, sample_rate: u32) -> Result<(), AudioError> {
        AudioError::validate(frequency, sample_rate)?;
        let rate = sample_rate;
        let frequency = frequency.clamp(0.001, Self::upper_limit_hz(rate));
        if self.frequency == frequency && self.sample_rate == rate {
            return Ok(());
        }
        self.frequency = frequency;
        self.sample_rate = rate;
        self.configure(frequency, rate, 1.);
        Ok(())
    }

    /// Omit resonances too close to or above Nyquist.
    pub(crate) fn resonance(hz: f64, bandwidth: f64, rate: u32) -> Self {
        let mut mode = Self::default();
        mode.retune(hz, bandwidth, rate);
        mode
    }

    pub(crate) fn retune(&mut self, hz: f64, bandwidth: f64, rate: u32) {
        if hz < Self::upper_limit_hz(rate) {
            self.configure(hz, rate, hz / bandwidth);
        } else {
            *self = Self::default();
        }
    }

    fn configure(&mut self, frequency: f64, rate: u32, q: f64) {
        let omega = std::f64::consts::TAU * frequency / f64::from(rate);
        let alpha = omega.sin() / (2. * q);
        let a0 = 1.0 + alpha;
        self.b0 = alpha / a0;
        self.a1 = -2.0 * omega.cos() / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    pub(crate) fn reset(&mut self) {
        self.delay1 = 0.0;
        self.delay2 = 0.0;
    }

    pub(crate) fn process(&mut self, input: f64) -> f64 {
        let output = self.b0 * input + self.delay1;
        self.delay1 = -self.a1 * output + self.delay2;
        self.delay2 = -self.b0 * input - self.a2 * output;
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(center: f64, input_frequency: f64) -> f64 {
        let mut filter = BandPass::default();
        filter.tune(center, 48_000).unwrap();
        let mut energy = 0.0;
        for index in 0..48_000 {
            let input = (std::f64::consts::TAU * input_frequency * index as f64 / 48_000.0).sin();
            let output = filter.process(input);
            assert!(output.is_finite());
            if index >= 4_000 {
                energy += output * output;
            }
        }
        (energy / 44_000.0).sqrt()
    }

    #[test]
    fn invalid_tuning_preserves_coefficients_and_history() {
        let mut filter = BandPass::default();
        let mut reference = BandPass::default();
        filter.tune(1000.0, 48_000).unwrap();
        reference.tune(1000.0, 48_000).unwrap();
        assert_eq!(filter.process(1.0), reference.process(1.0));
        for frequency in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            assert_eq!(
                filter.tune(frequency, 48_000),
                Err(AudioError::InvalidFrequency)
            );
        }
        assert_eq!(filter.tune(1000.0, 0), Err(AudioError::InvalidSampleRate));
        for _ in 0..100 {
            assert_eq!(filter.process(0.0), reference.process(0.0));
        }
    }

    #[test]
    fn band_pass_tracks_its_center_and_attenuates_distant_frequencies() {
        let center = response(1_000.0, 1_000.0);
        assert!((0.69..0.72).contains(&center));
        assert!(response(1_000.0, 100.0) < center * 0.15);
        assert!(response(1_000.0, 10_000.0) < center * 0.15);
        assert!(response(100.0, 100.0) > response(1_000.0, 100.0) * 5.0);
    }
}
