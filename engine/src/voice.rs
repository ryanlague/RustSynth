use crate::{
    envelope::Adsr,
    note::Note,
    oscillator::{OscillatorBank, OscillatorMixer},
    synth::{Formants, Onset, OnsetSettings, VoiceSample, Vowels},
};

pub(crate) struct Voice {
    pub(crate) active: bool,
    amplitude: f64,
    oscillators: OscillatorMixer,
    onset: Onset,
    // Only phrases need independent vowels on overlapping notes.
    vowel: Vowels,
    articulation: Option<OnsetSettings>,
    has_syllable: bool,
    elapsed_samples: usize,
    note_off_sec: f64,
    env: Adsr,
    strike_velocity: crate::looper::Velocity,
    pub(crate) audio_error: Option<crate::audio_error::AudioError>,
}

impl Voice {
    pub(crate) fn new(bank: impl Into<OscillatorBank>) -> Self {
        Self {
            active: false,
            amplitude: 0.,
            oscillators: OscillatorMixer::new(bank.into()),
            onset: Onset::default(),
            vowel: Default::default(),
            articulation: None,
            has_syllable: false,
            elapsed_samples: 0,
            note_off_sec: 0.0,
            strike_velocity: Default::default(),
            env: Adsr::new(0.0, 0.0, 1.0, 0.0),
            audio_error: None,
        }
    }

    pub(crate) fn reset_onset(&mut self) {
        self.onset.reset();
        self.vowel.reset();
    }

    pub(crate) fn set_syllable(&mut self, settings: Option<Formants>) {
        if settings.is_none() && !self.has_syllable {
            return;
        }
        self.has_syllable = settings.is_some();
        self.articulation = settings.and_then(OnsetSettings::from_formants);
        self.vowel.set_formants(settings);
    }

    pub(crate) fn has_started(&self) -> bool {
        self.active && self.elapsed_samples > 0
    }

    pub(crate) fn copy_oscillators(&mut self, other: &Self) {
        self.set_oscillators(other.oscillators.settings());
    }

    pub(crate) fn set_oscillators(&mut self, bank: OscillatorBank) {
        self.oscillators.set_bank(bank);
    }

    pub(crate) fn set_frequency(&mut self, frequency: f64) {
        self.oscillators.set_frequency(frequency);
    }

    pub(crate) fn set_dynamics(&mut self, note: &Note, global_amplitude: f64) {
        self.amplitude = note.amplitude * note.velocity.gain() * global_amplitude;
        self.oscillators.set_note(note.frequency, note.velocity);
    }

    pub(crate) fn set_envelope(&mut self, env: Adsr) {
        self.env = env.for_velocity(self.strike_velocity);
    }

    pub(crate) fn oscillator_position(&self) -> Option<(f64, f64)> {
        if !self.active {
            return None;
        }
        self.oscillators.lowest_position()
    }

    pub(crate) fn release(&mut self, sample_rate: u32) {
        if !self.active {
            return;
        }

        let elapsed = self.elapsed_samples as f64 / sample_rate as f64;
        self.note_off_sec = self.note_off_sec.min(elapsed);
    }

    pub(crate) fn start(&mut self, note: &Note, global_amplitude: f64) {
        self.set_dynamics(note, global_amplitude);
        self.note_off_sec = note.duration_sec;
        self.strike_velocity = note.velocity;
        self.set_envelope(note.env);

        self.set_syllable(None);
        self.oscillators.reset();
        self.onset.reset();
        self.elapsed_samples = 0;
        self.active = true;
    }

    pub(crate) fn start_held(&mut self, note: &Note, global_amplitude: f64) {
        self.start(note, global_amplitude);
        self.note_off_sec = f64::INFINITY;
    }

    #[cfg(test)]
    pub(crate) fn next_sample(&mut self, sample_rate: u32) -> f64 {
        self.render(sample_rate, 1., &mut (), None).source
    }

    pub(crate) fn render(
        &mut self,
        sample_rate: u32,
        weight: f64,
        tap: &mut impl crate::oscillator::LayerTap,
        settings: Option<&OnsetSettings>,
    ) -> VoiceSample {
        if !self.active {
            return VoiceSample::default();
        }
        let time = self.elapsed_samples as f64 / f64::from(sample_rate);
        if time >= self.note_off_sec + self.env.release_sec() {
            self.active = false;
            return VoiceSample::default();
        }
        let gain = self.amplitude * self.env.gain(time, self.note_off_sec);
        let sample =
            self.oscillators
                .render(time, sample_rate, &mut self.audio_error, gain * weight, tap);
        self.elapsed_samples += 1;
        let settings = if self.has_syllable {
            self.articulation.as_ref()
        } else {
            settings
        };
        let mut frame = if let Some(settings) = settings {
            self.onset.render(sample, time, sample_rate, settings)
        } else {
            VoiceSample {
                source: sample,
                onset: 0.,
            }
        };
        frame.source *= gain;
        if self.has_syllable {
            frame.source = self.vowel.process(frame.source, sample_rate);
        }
        frame.onset *= gain;
        frame
    }

    pub(crate) fn transition(&mut self, note: &Note, global_amplitude: f64, sample_rate: u32) {
        self.set_dynamics(note, global_amplitude);

        let elapsed = self.elapsed_samples as f64 / sample_rate as f64;
        self.note_off_sec = elapsed + note.duration_sec;
    }

    pub(crate) fn transition_held(&mut self, note: &Note, global_amplitude: f64, sample_rate: u32) {
        self.transition(note, global_amplitude, sample_rate);
        self.note_off_sec = f64::INFINITY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::waveform::Waveform;

    #[test]
    fn only_a_new_strike_recalculates_attack_velocity() {
        let mut voice = Voice::new(Waveform::Sine);
        let mut note = Note {
            frequency: 440.,
            start_sec: 0.,
            duration_sec: 1.,
            amplitude: 1.,
            velocity: crate::looper::Velocity::new(64).unwrap(),
            env: Adsr::new(0.002, 0., 1., 0.).with_soft_attack_ms(8),
        };
        voice.start_held(&note, 1.);
        let soft = voice.env.attack_sec();
        assert!((soft - 0.006).abs() < 0.0001);
        note.velocity = Default::default();
        voice.transition_held(&note, 1., 44100);
        voice.set_envelope(note.env);
        assert_eq!(voice.env.attack_sec(), soft);
        voice.start_held(&note, 1.);
        assert_eq!(voice.env.attack_sec(), 0.002);
        assert!(note.env.with_soft_attack_ms(101).validate().is_err());
    }

    #[test]
    fn kick_retriggers_consistently_and_decays_while_held() {
        let preset = crate::presets::synth_presets()
            .into_iter()
            .find(|preset| preset.name == "Kick")
            .unwrap();
        let note = Note {
            frequency: 65.0,
            start_sec: 0.0,
            duration_sec: 0.0,
            amplitude: 0.5,
            velocity: Default::default(),
            env: preset.settings.env,
        };
        let mut voice = Voice::new(Waveform::Kick);
        voice.start_held(&note, 0.25);
        let first: Vec<_> = (0..24_000).map(|_| voice.next_sample(48_000)).collect();
        assert!(
            first
                .iter()
                .all(|sample| sample.is_finite() && sample.abs() <= 0.125)
        );
        assert!(first[..10_000].iter().any(|sample| sample.abs() > 0.05));
        assert!(first[16_000..].iter().all(|sample| *sample == 0.0));
        voice.start_held(&note, 0.25);
        for sample in first.iter().take(2_000) {
            assert_eq!(voice.next_sample(48_000), *sample);
        }
    }

    #[test]
    fn noise_percussion_decays_to_silence_while_held_and_releases_normally() {
        for waveform in [Waveform::WhiteNoise, Waveform::FilteredNoise] {
            let mut voice = Voice::new(waveform);
            let note = Note {
                frequency: 440.0,
                start_sec: 0.0,
                duration_sec: 0.0,
                amplitude: 0.5,
                velocity: Default::default(),
                env: Adsr::new(0.0, 0.02, 0.0, 0.01),
            };
            voice.start_held(&note, 0.25);
            let samples: Vec<_> = (0..1_440).map(|_| voice.next_sample(48_000)).collect();
            assert!(samples[..960].iter().any(|sample| *sample != 0.0));
            assert!(samples.iter().all(|sample| sample.is_finite()));
            assert!(samples[960..].iter().all(|sample| *sample == 0.0));
            assert!(voice.oscillator_position().is_none());
            voice.release(48_000);
            for _ in 0..500 {
                voice.next_sample(48_000);
            }
            assert!(!voice.active);
        }
    }
}
