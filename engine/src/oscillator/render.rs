//! Per-voice phases and noise filters. Recalculate gain on pitch, velocity or patch changes.
use super::{MAX_OSCILLATORS, OscillatorBank, OscillatorSettings};
use crate::{
    audio_error::AudioError,
    constants::MIDDLE_C_HZ,
    looper::Velocity,
    waveform::{Noise, Waveform},
};

pub(crate) struct OscillatorMixer {
    bank: OscillatorBank,
    frequency: f64,
    velocity: Velocity,
    layers: [Oscillator; MAX_OSCILLATORS],
}

impl OscillatorMixer {
    pub fn new(bank: OscillatorBank) -> Self {
        let mut mixer = Self {
            bank,
            frequency: MIDDLE_C_HZ,
            velocity: Velocity::default(),
            layers: std::array::from_fn(|_| Oscillator::new()),
        };
        mixer.configure(0);
        mixer
    }

    pub fn settings(&self) -> OscillatorBank {
        self.bank
    }

    pub fn set_bank(&mut self, bank: OscillatorBank) {
        if self.bank != bank {
            let previous = self.bank.active().len();
            self.bank = bank;
            self.configure(previous);
        }
    }

    pub fn set_frequency(&mut self, frequency: f64) {
        self.set_note(frequency, self.velocity);
    }

    pub fn set_note(&mut self, frequency: f64, velocity: Velocity) {
        if self.frequency != frequency || self.velocity != velocity {
            self.frequency = frequency;
            self.velocity = velocity;
            self.update_gains();
        }
    }

    fn configure(&mut self, previous: usize) {
        for (i, setting) in self.bank.active().iter().enumerate() {
            if i >= previous {
                self.layers[i].reset();
            }
            self.layers[i].configure(*setting);
        }
        self.update_gains();
    }

    fn update_gains(&mut self) {
        let settings = self.bank.active();
        // All layers follow the played key, independent of harmonic and detuning.
        let mut octaves = None;
        let mut total = 0.;
        for (osc, setting) in self.layers.iter_mut().zip(settings) {
            let slope = f64::from(setting.key_track_db_per_octave);
            let mut level = f64::from(setting.level);
            if slope != 0. {
                let distance =
                    *octaves.get_or_insert_with(|| (self.frequency / MIDDLE_C_HZ).log2());
                // Bound extreme frequencies outside the musical range before exponentiation.
                let db = (slope * distance).clamp(-120., 120.);
                level *= 10_f64.powf(db / 20.);
            }
            osc.gain = level;
            total += level;
        }

        // Normalize before velocity and solo/mute, preserving intentionally quiet mixes.
        let divisor = total.max(f64::from(OscillatorSettings::MAX_LEVEL));
        let softness = 1. - self.velocity.gain();
        for (osc, setting) in self.layers.iter_mut().zip(settings) {
            let response = 1. - softness * f64::from(setting.velocity_sensitivity) / 100.;
            osc.gain = if setting.preview_muted {
                0.
            } else {
                osc.gain / divisor * response
            };
        }
    }

    fn active_mut(&mut self) -> &mut [Oscillator] {
        &mut self.layers[..self.bank.active().len()]
    }

    pub fn reset(&mut self) {
        for layer in self.active_mut() {
            layer.reset();
        }
    }

    pub fn lowest_position(&self) -> Option<(f64, f64)> {
        self.layers[..self.bank.active().len()]
            .iter()
            .filter_map(|osc| osc.position(self.frequency))
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    #[cfg(test)]
    pub fn sample(&mut self, time: f64, rate: u32, error: &mut Option<AudioError>) -> f64 {
        self.render(time, rate, error, 1., &mut ())
    }

    pub fn render<T: super::LayerTap>(
        &mut self,
        time: f64,
        rate: u32,
        error: &mut Option<AudioError>,
        gain: f64,
        tap: &mut T,
    ) -> f64 {
        let frequency = self.frequency;
        let mut mix = 0.;
        let mut layers = [0.; MAX_OSCILLATORS];
        for (i, layer) in self.active_mut().iter_mut().enumerate() {
            let sample = layer.sample(frequency, time, rate, error);
            mix += sample;
            if T::ENABLED {
                layers[i] = sample;
            }
        }
        let settings = self.bank.mix;
        let decay =
            f64::from(settings.decay) + frequency * f64::from(settings.decay_per_khz) / 1000.;
        let decay_gain = if decay > 0. {
            (-time * decay).exp()
        } else {
            1.
        };
        let mix_gain = f64::from(settings.gain);
        if T::ENABLED {
            tap.voice(
                &self.bank,
                &layers[..self.bank.active().len()],
                gain * decay_gain * mix_gain,
            );
        }
        mix * decay_gain * mix_gain
    }
}

struct Oscillator {
    waveform: Waveform,
    phase: f64,
    ratio: f64,
    offset_hz: f64,
    damping: f64,
    gain: f64,
    noise: Noise,
}

impl Oscillator {
    fn new() -> Self {
        Self {
            waveform: Waveform::Sine,
            phase: 0.,
            ratio: 1.,
            offset_hz: 0.,
            damping: 0.,
            gain: 1.,
            noise: Noise::new(),
        }
    }

    fn configure(&mut self, tuning: OscillatorSettings) {
        let waveform = tuning.waveform;
        if self.waveform != waveform {
            self.noise.reset_filter();
        }
        self.waveform = waveform;
        self.ratio = tuning.ratio();
        self.offset_hz = tuning.offset_hz.into();
        self.damping = tuning.damping.into();
    }

    fn reset(&mut self) {
        self.noise.reset_filter();
        self.phase = 0.;
    }

    fn position(&self, base: f64) -> Option<(f64, f64)> {
        let hz = base * self.ratio + self.offset_hz;
        (hz > 0.
            && self.gain > 0.
            && !matches!(
                self.waveform,
                Waveform::WhiteNoise | Waveform::FilteredNoise | Waveform::Kick
            ))
        .then_some((hz, self.phase))
    }

    fn sample(&mut self, base: f64, time: f64, rate: u32, error: &mut Option<AudioError>) -> f64 {
        if self.gain == 0. {
            return 0.;
        }
        let hz = base * self.ratio + self.offset_hz;
        // Transposed partials outside the playable range must not alias.
        if self.waveform != Waveform::WhiteNoise && (hz <= 0. || hz >= f64::from(rate) * 0.5) {
            return 0.;
        }
        if self.waveform == Waveform::FilteredNoise
            && let Err(e) = self.noise.tune(hz, rate)
        {
            *error = Some(e);
        }
        let sample = self.waveform.calculate(self.phase, &mut self.noise);
        let step = std::f64::consts::TAU * self.waveform.frequency_at(hz, time) / f64::from(rate);
        self.phase = (self.phase + step) % std::f64::consts::TAU;
        let output = sample * self.gain;
        if self.damping == 0. {
            output
        } else {
            output / (1. + self.damping * time).powi(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::InstrumentKind;

    #[test]
    fn piano_tracks_the_played_key_and_preserves_the_middle_c_balance() {
        let bank = InstrumentKind::Piano.preset().settings.oscillators;
        let mut mixer = OscillatorMixer::new(bank);
        let levels = bank.active();
        for octaves in [-2., 0., 2.] {
            mixer.set_frequency(MIDDLE_C_HZ * 2_f64.powf(octaves));
            let total: f64 = mixer.active_mut().iter().map(|layer| layer.gain).sum();
            assert!((total - 1.).abs() < 1e-10);
            for (i, layer) in levels.iter().enumerate().skip(1) {
                let slope = f64::from(layer.key_track_db_per_octave)
                    - f64::from(levels[0].key_track_db_per_octave);
                let relative = mixer.layers[i].gain / mixer.layers[0].gain;
                let original = f64::from(layer.level) / f64::from(levels[0].level);
                let db = 20. * (relative / original).log10();
                assert!((db - slope * octaves).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn solo_keeps_the_same_pitch_dependent_gain_as_the_full_mix() {
        let bank = InstrumentKind::Piano.preset().settings.oscillators;
        let mut solo = bank;
        for (i, layer) in solo.active_mut().iter_mut().enumerate() {
            layer.preview_muted = i != 3;
        }
        let mut mixer = OscillatorMixer::new(bank);
        for hz in [110., 880.] {
            mixer.set_bank(bank);
            mixer.set_frequency(hz);
            let gain = mixer.layers[3].gain;
            assert!(gain > 0.);
            mixer.set_bank(solo);
            assert_eq!(mixer.layers[0].gain, 0.);
            assert_eq!(mixer.layers[3].gain, gain);
        }
    }
}
