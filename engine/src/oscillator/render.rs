//! Per-voice phases and noise filters. Recalculate gain on pitch, velocity or patch changes.
use super::{MAX_OSCILLATORS, OscillatorBank, OscillatorSettings, StringCount};
use crate::{
    audio_error::AudioError,
    constants::{MIDDLE_C_HZ, MIDI_MIDDLE_C, SEMITONES_PER_OCTAVE},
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
        if self.frequency == frequency && self.velocity == velocity {
            return;
        }
        if self.frequency != frequency {
            self.frequency = frequency;
            self.update_pitch();
        }
        self.velocity = velocity;
        self.update_gains();
    }

    fn configure(&mut self, previous: usize) {
        for (i, setting) in self.bank.active().iter().enumerate() {
            if i >= previous {
                self.layers[i].reset();
            }
            self.layers[i].configure(*setting);
        }
        self.update_pitch();
        self.update_gains();
    }

    fn update_pitch(&mut self) {
        let b = self.bank.mix.harmonic_stretch.coefficient(self.frequency);
        for (osc, setting) in self.layers.iter_mut().zip(self.bank.active()) {
            osc.tune(self.frequency, setting, b);
        }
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

        if let Some(strings) = self.bank.mix.string_count {
            let distance = octaves.unwrap_or_else(|| (self.frequency / MIDDLE_C_HZ).log2());
            balance_strings(
                &mut self.layers,
                settings,
                strings,
                f64::from(MIDI_MIDDLE_C) + f64::from(SEMITONES_PER_OCTAVE) * distance,
            );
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
            .filter_map(Oscillator::position)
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
        let pitch = self.bank.mix.pitch.ratio(time);
        let mut mix = 0.;
        let mut layers = [0.; MAX_OSCILLATORS];
        for (i, layer) in self.active_mut().iter_mut().enumerate() {
            let sample = layer.sample(time, rate, error, pitch);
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

/// Keep the combined fundamental level steady as extra strings fade in.
fn balance_strings(
    layers: &mut [Oscillator],
    settings: &[OscillatorSettings],
    strings: StringCount,
    key: f64,
) {
    let mut unisons = layers
        .iter_mut()
        .zip(settings)
        .filter(|(osc, setting)| setting.harmonic == 1 && osc.is_periodic());
    let Some((first, root)) = unisons.next() else {
        return;
    };
    let matching = unisons.filter(|(_, setting)| setting.octave == root.octave);
    for ((extra, _), full_key) in matching.zip([strings.second_key, strings.third_key]) {
        let fade =
            ((f64::from(full_key) - key) / f64::from(StringCount::FADE_SEMITONES)).clamp(0., 1.);
        let transfer = extra.gain * fade;
        first.gain += transfer;
        extra.gain -= transfer;
    }
}

struct Oscillator {
    waveform: Waveform,
    phase: f64,
    ratio: f64,
    hz: f64,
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
            hz: 0.,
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
        self.damping = tuning.damping.into();
    }

    fn reset(&mut self) {
        self.noise.reset_filter();
        self.phase = 0.;
    }

    fn is_periodic(&self) -> bool {
        matches!(
            self.waveform,
            Waveform::Sine | Waveform::Triangle | Waveform::Sawtooth | Waveform::Square
        )
    }

    fn tune(&mut self, base: f64, setting: &OscillatorSettings, b: f64) {
        let mut hz = base * self.ratio;
        if b > 0. && setting.harmonic > 1 && self.is_periodic() {
            // Normalize the stiff-string model to keep the fundamental in tune.
            let n = f64::from(setting.harmonic);
            hz *= ((1. + b * n * n) / (1. + b)).sqrt();
        }
        self.hz = hz + f64::from(setting.offset_hz);
    }

    fn position(&self) -> Option<(f64, f64)> {
        (self.hz > 0. && self.gain > 0. && self.is_periodic()).then_some((self.hz, self.phase))
    }

    fn sample(&mut self, time: f64, rate: u32, error: &mut Option<AudioError>, pitch: f64) -> f64 {
        if self.gain == 0. {
            return 0.;
        }
        let hz = if pitch != 1. && self.is_periodic() {
            self.hz * pitch
        } else {
            self.hz
        };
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
    fn pitch_motion_moves_the_whole_harmonic_stack_without_retuning_the_bank() {
        let mut bank = OscillatorBank::from(Waveform::Sine);
        bank.add(OscillatorSettings {
            harmonic: 2,
            ..Default::default()
        })
        .unwrap();
        bank.mix.pitch.scoop_cents = 100;
        let mut mixer = OscillatorMixer::new(bank);
        mixer.set_frequency(440.);
        mixer.sample(0., 48000, &mut None);
        let step = std::f64::consts::TAU * 440. / 48000.;
        let start = step * 2_f64.powf(-100. / 1200.);
        for (i, osc) in mixer.layers[..2].iter().enumerate() {
            assert!((osc.phase - start * (i + 1) as f64).abs() < 1e-12);
        }
        mixer.sample(0.1, 48000, &mut None);
        assert!((mixer.layers[0].phase - start - step).abs() < 1e-12);
        assert_eq!(mixer.frequency, 440.);
    }

    #[test]
    fn piano_crossfades_unisons_without_changing_the_harmonic_balance() {
        let bank = InstrumentKind::Piano.preset().settings.oscillators;
        let mut mixer = OscillatorMixer::new(bank);
        let mut fixed = bank;
        fixed.mix.string_count = None;
        let mut reference = OscillatorMixer::new(fixed);
        for (key, second, third) in [
            (28., 0., 0.),
            (34., 0.5, 0.),
            (36., 1., 0.),
            (46., 1., 0.5),
            (48., 1., 1.),
            (72., 1., 1.),
        ] {
            let hz = MIDDLE_C_HZ * 2_f64.powf((key - 60.) / 12.);
            mixer.set_frequency(hz);
            reference.set_frequency(hz);
            for (index, fraction) in [(1, second), (2, third)] {
                assert!(
                    (mixer.layers[index].gain - reference.layers[index].gain * fraction).abs()
                        < 1e-12
                );
            }
            let sum = |m: &OscillatorMixer| m.layers[..3].iter().map(|o| o.gain).sum::<f64>();
            assert!((sum(&mixer) - sum(&reference)).abs() < 1e-12);
            assert_eq!(mixer.layers[3].gain, reference.layers[3].gain);
        }
    }

    #[test]
    fn piano_tracks_the_played_key_and_preserves_the_middle_c_balance() {
        let bank = InstrumentKind::Piano.preset().settings.oscillators;
        let mut mixer = OscillatorMixer::new(bank);
        let levels = bank.active();
        for octaves in [-2., 0., 2.] {
            mixer.set_frequency(MIDDLE_C_HZ * 2_f64.powf(octaves));
            let total: f64 = mixer.active_mut().iter().map(|layer| layer.gain).sum();
            assert!((total - 1.).abs() < 1e-10);
            let fundamental: f64 = mixer.layers[..3].iter().map(|layer| layer.gain).sum();
            let original_fundamental: f64 =
                levels[..3].iter().map(|layer| f64::from(layer.level)).sum();
            for (i, layer) in levels.iter().enumerate().skip(3) {
                let slope = f64::from(layer.key_track_db_per_octave)
                    - f64::from(levels[0].key_track_db_per_octave);
                let relative = mixer.layers[i].gain / fundamental;
                let original = f64::from(layer.level) / original_fundamental;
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

    #[test]
    fn stretch_retunes_live_layers_without_resetting_phase() {
        let mut bank = OscillatorBank::new(OscillatorSettings {
            harmonic: 4,
            offset_hz: -0.5,
            ..Default::default()
        });
        let mut mixer = OscillatorMixer::new(bank);
        mixer.sample(0., 44100, &mut None);
        let (hz, phase) = mixer.lowest_position().unwrap();
        assert_eq!(hz, 4. * MIDDLE_C_HZ - 0.5);
        assert!(phase > 0.);
        bank.mix.harmonic_stretch = crate::oscillator::HarmonicStretch {
            bass: 300,
            middle: 100,
            treble: 500,
        };
        mixer.set_bank(bank);
        for (ratio, ppm) in [
            (1., 100.),
            (0.5, 200.),
            (0.125, 300.),
            (2., 300.),
            (8., 500.),
        ] {
            let base = ratio * MIDDLE_C_HZ;
            mixer.set_frequency(base);
            let (hz, current_phase) = mixer.lowest_position().unwrap();
            let b: f64 = ppm / 1e6;
            let expected = 4. * base * ((1. + 16. * b) / (1. + b)).sqrt() - 0.5;
            assert!((hz - expected).abs() < 1e-9);
            assert_eq!(phase, current_phase);
        }
        mixer.set_frequency(5500.);
        assert_eq!(mixer.sample(0., 44100, &mut None), 0.);
    }

    #[test]
    fn stretch_preserves_unisons_noise_and_kick_tuning() {
        let mut bank = OscillatorBank::new(OscillatorSettings {
            offset_hz: 0.75,
            ..Default::default()
        });
        for waveform in [
            Waveform::Kick,
            Waveform::FilteredNoise,
            Waveform::WhiteNoise,
        ] {
            bank.add(OscillatorSettings {
                waveform,
                harmonic: 3,
                ..Default::default()
            })
            .unwrap();
        }
        bank.mix.harmonic_stretch.middle = 500;
        let mixer = OscillatorMixer::new(bank);
        assert_eq!(mixer.layers[0].hz, MIDDLE_C_HZ + 0.75);
        for layer in &mixer.layers[1..4] {
            assert_eq!(layer.hz, MIDDLE_C_HZ * 3.);
        }
    }
}
