mod piano;

use crate::filter::BandPass;

use std::sync::atomic::{AtomicU64, Ordering};

/// Per-voice pseudo-random state: no locks or allocation during playback.
pub(crate) struct Noise {
    state: u64,
    filter: BandPass,
}

impl Noise {
    pub fn new() -> Self {
        static NEXT_SEED: AtomicU64 = AtomicU64::new(0x1234_5678_9abc_def0);
        Self {
            state: NEXT_SEED.fetch_add(1, Ordering::Relaxed),
            filter: BandPass::default(),
        }
    }

    pub fn tune(
        &mut self,
        frequency: f64,
        sample_rate: u32,
    ) -> Result<(), crate::audio_error::AudioError> {
        self.filter.tune(frequency, sample_rate)
    }

    pub fn reset_filter(&mut self) {
        self.filter.reset();
    }

    fn next_sample(&mut self) -> f64 {
        // SplitMix64, mapped uniformly to [-1, 1).
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut bits = self.state;
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        bits ^= bits >> 31;
        (bits >> 11) as f64 * (2.0 / 9_007_199_254_740_992.0) - 1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Waveform {
    Sine,
    Triangle,
    Square,
    Sawtooth,
    WhiteNoise,
    FilteredNoise,
    Kick,
    Piano,
}

impl Waveform {
    pub fn name(self) -> &'static str {
        match self {
            Self::Sine => "Sine",
            Self::Triangle => "Triangle",
            Self::Square => "Square",
            Self::Sawtooth => "Sawtooth",
            Self::WhiteNoise => "White noise",
            Self::FilteredNoise => "Filtered noise",
            Self::Kick => "Kick",
            Self::Piano => "Acoustic piano",
        }
    }

    pub(crate) fn calculate(
        &self,
        phase: f64,
        frequency: f64,
        time: f64,
        sample_rate: u32,
        noise: &mut Noise,
    ) -> f64 {
        match self {
            Waveform::Piano => piano::sample(phase, frequency, time, sample_rate),
            Waveform::Sine | Waveform::Kick => phase.sin(),
            Waveform::WhiteNoise => noise.next_sample(),
            Waveform::FilteredNoise => {
                let sample = noise.next_sample();
                noise.filter.process(sample)
            }
            Waveform::Square => {
                if phase.sin() >= 0.0 {
                    1.0
                } else {
                    -1.0
                }
            }
            Waveform::Sawtooth => {
                let cycle_position = phase / std::f64::consts::TAU;
                2.0 * cycle_position - 1.0
            }
            Waveform::Triangle => {
                let cycle_position = phase / std::f64::consts::TAU;
                1.0 - 4.0 * (cycle_position - 0.5).abs()
            }
        }
    }

    pub fn frequency_at(&self, base_frequency: f64, time: f64) -> f64 {
        if *self == Self::Kick {
            // A short pitch transient falls from four times the note frequency
            // toward its body pitch. The amplitude still follows the normal ADSR.
            base_frequency * (1.0 + 3.0 * (-time / 0.02).exp())
        } else {
            base_frequency
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kick_pitch_sweeps_down_to_its_body_frequency() {
        let base = 65.0;
        assert_eq!(Waveform::Kick.frequency_at(base, 0.0), base * 4.0);
        assert!(Waveform::Kick.frequency_at(base, 0.02) < base * 4.0);
        assert!(Waveform::Kick.frequency_at(base, 0.08) < Waveform::Kick.frequency_at(base, 0.02));
        assert!((Waveform::Kick.frequency_at(base, 0.3) - base).abs() < 0.001);
        assert_eq!(Waveform::Sine.frequency_at(base, 0.0), base);
        assert_eq!(Waveform::Sine.frequency_at(base, 0.3), base);
    }

    #[test]
    fn white_noise_is_bounded_balanced_and_not_tied_to_note_phase() {
        let mut a = Noise {
            state: 1,
            filter: BandPass::default(),
        };
        let mut b = Noise {
            state: 1,
            filter: BandPass::default(),
        };
        let mut sum = 0.0;
        let mut energy = 0.0;
        let mut correlation = 0.0;
        let mut previous = 0.0;
        for index in 0..16_384 {
            let sample = Waveform::WhiteNoise.calculate(0.0, 440.0, 0.0, 44100, &mut a);
            assert_eq!(
                sample,
                Waveform::WhiteNoise.calculate(index as f64, 440.0, 0.0, 44100, &mut b)
            );
            assert!((-1.0..1.0).contains(&sample));
            sum += sample;
            energy += sample * sample;
            correlation += previous * sample;
            previous = sample;
        }
        assert!((sum / 16_384.0).abs() < 0.02);
        assert!((0.3..0.37).contains(&(energy / 16_384.0)));
        assert!((correlation / energy).abs() < 0.04);
    }

    #[test]
    fn different_voices_do_not_start_with_identical_noise() {
        let mut a = Noise::new();
        let mut b = Noise::new();
        assert_ne!(a.next_sample(), b.next_sample());
    }
}
