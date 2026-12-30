//! A fixed-capacity bank of independent oscillators sharing a voice envelope.
mod patch;
mod pitch;
pub use pitch::PitchMotion;
mod render;
use crate::{
    config::{self, MAX_OSCILLATORS},
    waveform::Waveform,
};
pub(crate) use render::OscillatorMixer;
use serde::{Deserialize, Serialize};

/// Optional, allocation-free observation of active voices before the synth filter.
/// A renderer without a tap compiles out the per-layer buffer and sample copies.
pub trait LayerTap {
    const ENABLED: bool = true;
    fn source(&mut self, id: u8, gain: f64);
    fn voice(&mut self, bank: &OscillatorBank, samples: &[f64], gain: f64);
}

impl LayerTap for () {
    const ENABLED: bool = false;
    fn source(&mut self, _: u8, _: f64) {}
    fn voice(&mut self, _: &OscillatorBank, _: &[f64], _: f64) {}
}

/// Level in percent, coarse tuning in octaves and fine tuning in cents.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OscillatorSettings {
    pub waveform: Waveform,
    #[serde(default = "full_level")]
    pub level: f32,
    /// Extra attenuation at soft velocities, in percent.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub velocity_sensitivity: f32,
    /// Level change in dB per octave above middle C, before velocity scaling.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub key_track_db_per_octave: f32,
    /// Silence this layer after normalization for Studio auditions only.
    #[serde(skip)]
    pub preview_muted: bool,
    #[serde(default)]
    pub octave: i8,
    #[serde(default)]
    pub detune_cents: i8,
    #[serde(default = "fundamental", skip_serializing_if = "is_fundamental")]
    pub harmonic: u8,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset_hz: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub damping: f32,
}

fn fundamental() -> u8 {
    1
}
fn is_fundamental(value: &u8) -> bool {
    *value == 1
}
fn is_zero(value: &f32) -> bool {
    *value == 0.
}

fn full_level() -> f32 {
    OscillatorSettings::MAX_LEVEL
}
impl Default for OscillatorSettings {
    fn default() -> Self {
        Self {
            waveform: Waveform::Sine,
            level: full_level(),
            velocity_sensitivity: 0.,
            key_track_db_per_octave: 0.,
            preview_muted: false,
            octave: 0,
            detune_cents: 0,
            harmonic: 1,
            offset_hz: 0.,
            damping: 0.,
        }
    }
}
impl OscillatorSettings {
    pub const MAX_LEVEL: f32 = 100.;
    pub const MAX_KEY_TRACK: f32 = 6.;
    pub const MAX_HARMONIC: u8 = 32;
    pub const MAX_OFFSET: f32 = 100.;
    pub const MAX_DAMPING: f32 = 100.;
    pub const MAX_DETUNE: i8 = 100;
    fn validate(self) -> Result<(), String> {
        if !(1..=Self::MAX_HARMONIC).contains(&self.harmonic) {
            return Err(format!("Harmonic must be 1–{}", Self::MAX_HARMONIC));
        }
        if !(-Self::MAX_OFFSET..=Self::MAX_OFFSET).contains(&self.offset_hz) {
            return Err(format!("Offset must be within ±{} Hz", Self::MAX_OFFSET));
        }
        if !(0.0..=Self::MAX_DAMPING).contains(&self.damping) {
            return Err(format!("Damping must be 0–{}", Self::MAX_DAMPING));
        }
        if !(-Self::MAX_KEY_TRACK..=Self::MAX_KEY_TRACK).contains(&self.key_track_db_per_octave) {
            return Err(format!(
                "Key tracking must be within ±{} dB/octave",
                Self::MAX_KEY_TRACK
            ));
        }
        if !(0.0..=100.).contains(&self.velocity_sensitivity) {
            return Err("Velocity sensitivity must be 0–100%".into());
        }
        if !(0.0..=Self::MAX_LEVEL).contains(&self.level) {
            return Err(format!("Oscillator level must be 0–{}%", Self::MAX_LEVEL));
        }
        if !(config::MIN_OCTAVE_SHIFT..=config::MAX_OCTAVE_SHIFT).contains(&self.octave) {
            return Err(format!(
                "Oscillator octave must be {} to {}",
                config::MIN_OCTAVE_SHIFT,
                config::MAX_OCTAVE_SHIFT
            ));
        }
        if self.detune_cents.unsigned_abs() > Self::MAX_DETUNE as u8 {
            return Err(format!(
                "Oscillator detuning must be within ±{} cents",
                Self::MAX_DETUNE
            ));
        }
        Ok(())
    }

    fn ratio(self) -> f64 {
        f64::from(self.harmonic)
            * (f64::from(self.octave) + f64::from(self.detune_cents) / 1200.).exp2()
    }
}

/// String stiffness coefficient B in parts per million at C2, C4 and C6.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HarmonicStretch {
    pub bass: u16,
    pub middle: u16,
    pub treble: u16,
}

impl HarmonicStretch {
    pub const MAX_PPM: u16 = 10_000;

    fn is_off(&self) -> bool {
        *self == Self::default()
    }

    fn validate(self) -> Result<(), String> {
        if [self.bass, self.middle, self.treble]
            .into_iter()
            .any(|v| v > Self::MAX_PPM)
        {
            return Err(format!("Harmonic stretch must be 0–{} ppm", Self::MAX_PPM));
        }
        Ok(())
    }

    /// Interpolate in octaves and hold the end values outside C2–C6.
    fn coefficient(self, hz: f64) -> f64 {
        if self.is_off() {
            return 0.;
        }
        let distance = (hz / crate::constants::MIDDLE_C_HZ).log2() / 2.;
        let end = if distance < 0. {
            self.bass
        } else {
            self.treble
        };
        let middle = f64::from(self.middle);
        (middle + (f64::from(end) - middle) * distance.abs().min(1.)) / 1_000_000.
    }
}

/// MIDI keys where the second and third unison strings reach full level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StringCount {
    pub second_key: u8,
    pub third_key: u8,
}

impl Default for StringCount {
    fn default() -> Self {
        Self {
            second_key: 36,
            third_key: 48,
        }
    }
}

impl StringCount {
    pub const FADE_SEMITONES: u8 = 4;

    fn validate(self) -> Result<(), String> {
        if self.second_key > self.third_key || self.third_key > crate::constants::MIDI_MAX_PITCH {
            return Err("String keys must be in ascending order from 0 to 127".into());
        }
        Ok(())
    }
}

/// Shared tuning, gain and decay for an oscillator bank.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OscillatorMix {
    #[serde(skip_serializing_if = "PitchMotion::is_default")]
    pub pitch: PitchMotion,
    pub gain: f32,
    pub decay: f32,
    pub decay_per_khz: f32,
    #[serde(skip_serializing_if = "HarmonicStretch::is_off")]
    pub harmonic_stretch: HarmonicStretch,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub string_count: Option<StringCount>,
}

impl Default for OscillatorMix {
    fn default() -> Self {
        Self {
            pitch: PitchMotion::default(),
            gain: 1.,
            decay: 0.,
            decay_per_khz: 0.,
            harmonic_stretch: HarmonicStretch::default(),
            string_count: None,
        }
    }
}

impl OscillatorMix {
    pub const MAX_GAIN: f32 = 2.;
    pub const MAX_DECAY: f32 = 100.;

    fn validate(self) -> Result<(), String> {
        self.pitch.validate()?;
        self.harmonic_stretch.validate()?;
        if let Some(strings) = self.string_count {
            strings.validate()?;
        }
        if !(0.0..=Self::MAX_GAIN).contains(&self.gain) {
            return Err(format!("Oscillator gain must be 0–{}", Self::MAX_GAIN));
        }
        if ![self.decay, self.decay_per_khz]
            .iter()
            .all(|x| (0.0..=Self::MAX_DECAY).contains(x))
        {
            return Err(format!(
                "Oscillator decay rates must be 0–{}",
                Self::MAX_DECAY
            ));
        }
        Ok(())
    }
}

/// A patch always has at least one oscillator. Unused slots stay at defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OscillatorBank {
    pub mix: OscillatorMix,
    slots: [OscillatorSettings; MAX_OSCILLATORS],
    count: u8,
}

impl From<Waveform> for OscillatorBank {
    fn from(waveform: Waveform) -> Self {
        Self::new(OscillatorSettings {
            waveform,
            ..Default::default()
        })
    }
}

impl OscillatorBank {
    pub fn new(first: OscillatorSettings) -> Self {
        const {
            assert!(MAX_OSCILLATORS > 0 && MAX_OSCILLATORS <= u8::MAX as usize);
        }
        let mut slots = [OscillatorSettings::default(); MAX_OSCILLATORS];
        slots[0] = first;
        Self {
            slots,
            count: 1,
            mix: OscillatorMix::default(),
        }
    }
    /// Keyboard waveform shortcuts target the first layer.
    pub fn first_waveform(&self) -> Waveform {
        self.slots[0].waveform
    }
    pub fn set_first_waveform(&mut self, waveform: Waveform) {
        self.slots[0].waveform = waveform
    }
    pub fn active(&self) -> &[OscillatorSettings] {
        &self.slots[..usize::from(self.count)]
    }

    pub fn active_mut(&mut self) -> &mut [OscillatorSettings] {
        &mut self.slots[..usize::from(self.count)]
    }
    pub fn add(&mut self, settings: OscillatorSettings) -> Result<(), String> {
        let slot = self
            .slots
            .get_mut(usize::from(self.count))
            .ok_or_else(|| format!("At most {MAX_OSCILLATORS} oscillators per voice"))?;
        settings.validate()?;
        *slot = settings;
        self.count += 1;
        Ok(())
    }
    pub fn remove(&mut self, index: usize) -> Result<(), String> {
        if index >= self.active().len() {
            return Err("Unknown oscillator".into());
        }
        if self.count == 1 {
            return Err("Keep at least one oscillator".into());
        }
        self.active_mut()[index..].rotate_left(1);
        self.count -= 1;
        self.slots[usize::from(self.count)] = OscillatorSettings::default();
        Ok(())
    }
    pub fn validate(&self) -> Result<(), String> {
        self.mix.validate()?;
        for layer in self.active() {
            layer.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        envelope::Adsr,
        presets::InstrumentKind,
        synth::{Synth, VoiceMode},
    };
    use std::f64::consts::TAU;
    const RATE: u32 = 48000;

    fn pair() -> OscillatorBank {
        let mut bank = OscillatorBank::new(OscillatorSettings {
            waveform: Waveform::Sine,
            level: 75.,
            octave: -1,
            detune_cents: -9,
            ..Default::default()
        });
        bank.add(OscillatorSettings {
            waveform: Waveform::Triangle,
            level: 50.,
            octave: 1,
            detune_cents: 13,
            ..Default::default()
        })
        .unwrap();
        bank
    }

    fn start(mix: OscillatorBank, mode: VoiceMode) -> Synth {
        let mut synth = Synth::new(1, mix, mode);
        synth.set_envelope(Adsr::new(0., 0., 1., 0.));
        synth.note_on(1, 440., 1., 1., RATE);
        synth
    }

    #[test]
    fn stretch_is_optional_and_bounded() {
        let mut mix: OscillatorMix = serde_json::from_str(r#"{"gain":0.9}"#).unwrap();
        assert!(mix.harmonic_stretch.is_off());
        assert!(
            serde_json::to_value(mix)
                .unwrap()
                .get("harmonic_stretch")
                .is_none()
        );
        mix.harmonic_stretch.bass = HarmonicStretch::MAX_PPM + 1;
        assert!(mix.validate().is_err());
    }

    #[test]
    fn waveform_shortcut_preserves_tuning_and_other_layers() {
        let mut synth = start(pair(), VoiceMode::Polyphonic);
        synth.set_waveform(Waveform::Square);

        let mut expected = pair();
        expected.active_mut()[0].waveform = Waveform::Square;
        let mut reference = start(expected, VoiceMode::Polyphonic);
        for _ in 0..256 {
            assert_eq!(synth.next_sample(RATE), reference.next_sample(RATE));
        }
    }

    #[test]
    fn two_independent_pitches_share_one_voice_and_release() {
        let mut synth = start(pair(), VoiceMode::Polyphonic);
        let a = 220. * 2_f64.powf(-9. / 1200.);
        let b = 880. * 2_f64.powf(13. / 1200.);
        assert_eq!(synth.active_voice_count(), 1);
        assert!((synth.lowest_oscillator().unwrap().0 - a).abs() < 1e-10);
        for i in 0..RATE / 4 {
            let t = f64::from(i) / f64::from(RATE);
            let triangle = 1. - 4. * ((t * b).fract() - 0.5).abs();
            let expected = 0.6 * (TAU * t * a).sin() + 0.4 * triangle;
            assert!((synth.next_sample(RATE) - expected).abs() < 1e-9);
        }
        synth.note_off(1, 1., RATE);
        assert_eq!(synth.next_sample(RATE), 0.);
        assert!(!synth.is_active());
    }

    #[test]
    fn level_trims_mute_and_legato_retains_the_second_phase() {
        let mut mix = pair();
        mix.active_mut()[0].level = 0.;
        let mut synth = start(mix, VoiceMode::Legato);
        for _ in 0..117 {
            assert!(synth.next_sample(RATE).abs() <= 0.5);
        }
        let (freq, phase) = synth.lowest_oscillator().unwrap();
        assert!(freq > 880. && phase > 0.);
        synth.note_on(2, 220., 1., 1., RATE);
        assert_eq!(synth.lowest_oscillator(), Some((freq / 2., phase)));
        synth.note_off(2, 1., RATE);
        assert_eq!(synth.lowest_oscillator(), Some((freq, phase)));
        mix.remove(1).unwrap();
        synth.set_oscillators(mix);
        assert_eq!(synth.next_sample(RATE), 0.);
        assert_eq!(synth.lowest_oscillator(), None);
    }

    #[test]
    fn identical_layers_match_single_oscillator_even_across_mono_retriggers() {
        let mut original = start(Waveform::Sine.into(), VoiceMode::Monophonic);
        let mut bank = OscillatorBank::from(Waveform::Sine);
        for _ in 1..MAX_OSCILLATORS {
            bank.add(OscillatorSettings::default()).unwrap();
        }
        let mut layered = start(bank, VoiceMode::Monophonic);
        assert_eq!(layered.active_voice_count(), 1);
        for id in 2..5 {
            for _ in 0..1600 {
                // Summing many layers rounds differently from a single oscillator.
                assert!((layered.next_sample(RATE) - original.next_sample(RATE)).abs() < 1e-12);
            }
            for synth in [&mut original, &mut layered] {
                synth.note_on(id, 110. * f64::from(id), 1., 1., RATE);
            }
        }
    }

    #[test]
    fn raised_layer_above_nyquist_does_not_fold_back_into_the_mix() {
        let mut mix = pair();
        mix.active_mut()[0].level = 0.;
        mix.active_mut()[1].octave = 3;
        let mut synth = start(mix, VoiceMode::Polyphonic);
        for _ in 0..100 {
            assert_eq!(synth.next_sample(6000), 0.);
        }
    }

    #[test]
    fn bank_enforces_capacity_and_serializes_only_active_layers() {
        let mut bank = pair();
        let original = bank;
        for i in 2..MAX_OSCILLATORS {
            bank.add(OscillatorSettings {
                level: i as f32,
                ..Default::default()
            })
            .unwrap();
        }
        assert!(bank.add(OscillatorSettings::default()).is_err());
        let mut full = serde_json::to_value(bank).unwrap();
        assert_eq!(
            serde_json::from_value::<OscillatorBank>(full.clone()).unwrap(),
            bank
        );
        let items = full["oscillators"].as_array_mut().unwrap();
        items.push(items[0].clone());
        let mut patch = serde_json::to_value(InstrumentKind::Piano.preset().settings).unwrap();
        patch["oscillators"] = full["oscillators"].take();
        let error = serde_json::from_value::<crate::live_engine::SynthSettings>(patch).unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("At most {MAX_OSCILLATORS} oscillators")),
            "{error}"
        );
        assert!(serde_json::from_str::<OscillatorBank>(r#"{"oscillators":[]}"#).is_err());
        assert!(bank.remove(MAX_OSCILLATORS).is_err());
        bank.remove(1).unwrap();
        assert_eq!(bank.active()[1].level, 2.);
        while bank.active().len() > 1 {
            bank.remove(1).unwrap();
        }
        assert!(bank.remove(0).is_err());
        assert_eq!(
            serde_json::to_value(bank).unwrap()["oscillators"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        bank.add(original.active()[1]).unwrap();
        assert_eq!(bank, original);
    }

    #[test]
    fn old_waveform_and_pair_patches_upgrade_to_lists() {
        use crate::live_engine::SynthSettings;
        let mut patch = InstrumentKind::Piano.preset().settings;
        let mut legacy = serde_json::to_value(patch).unwrap();
        assert!(legacy.get("waveform").is_none());
        legacy.as_object_mut().unwrap().remove("oscillators");
        legacy.as_object_mut().unwrap().remove("oscillator_mix");
        legacy["waveform"] = serde_json::json!("Piano");
        assert_eq!(
            serde_json::from_value::<SynthSettings>(legacy.clone()).unwrap(),
            patch
        );
        legacy["waveform"] = serde_json::json!("Sine");
        legacy["oscillators"] = serde_json::json!({
            "a": {"level": 75, "octave": -1, "detune_cents": -9},
            "b": {
                "waveform": "Triangle",
                "tuning": {"level": 50, "octave": 1, "detune_cents": 13}
            }
        });
        patch.oscillators = pair();
        assert_eq!(
            serde_json::from_value::<SynthSettings>(legacy).unwrap(),
            patch
        );
        let saved = serde_json::to_value(patch).unwrap();
        assert_eq!(saved["oscillators"].as_array().unwrap().len(), 2);
        assert_eq!(
            serde_json::from_value::<SynthSettings>(saved).unwrap(),
            patch
        );
    }

    #[test]
    fn legacy_piano_list_keeps_its_volume_and_tuning() {
        let bank: OscillatorBank = serde_json::from_value(serde_json::json!({
            "oscillators": [{"waveform": "Piano", "level": 50, "octave": -1}]
        }))
        .unwrap();
        let reference = InstrumentKind::Piano.preset().settings.oscillators;
        assert_eq!(bank.mix.gain, reference.mix.gain / 2.);
        assert_eq!(bank.mix.decay_per_khz, reference.mix.decay_per_khz / 2.);
        assert!(bank.active().iter().all(|layer| layer.octave == -1));
    }

    #[test]
    fn string_count_is_opt_in_and_validates_key_order() {
        let mut bank = pair();
        assert!(bank.mix.string_count.is_none());
        for (second_key, third_key) in [(48, 36), (36, 128)] {
            bank.mix.string_count = Some(StringCount {
                second_key,
                third_key,
            });
            assert!(bank.validate().is_err());
        }
    }

    #[test]
    fn invalid_layers_are_rejected() {
        for invalid in [
            serde_json::json!({"harmonic": 0}),
            serde_json::json!({"velocity_sensitivity": 101}),
            serde_json::json!({"key_track_db_per_octave": -6.1}),
            serde_json::json!({"offset_hz": -101.}),
            serde_json::json!({"damping": -1.}),
        ] {
            let mut layer = invalid;
            layer["waveform"] = "Sine".into();
            assert!(
                serde_json::from_value::<OscillatorBank>(
                    serde_json::json!({"oscillators":[layer]})
                )
                .is_err()
            );
        }
        let mut bank = pair();
        bank.active_mut()[0].level = 101.;
        assert!(bank.validate().is_err());
        bank.active_mut()[0] = OscillatorSettings::default();
        bank.active_mut()[1].octave = config::MAX_OCTAVE_SHIFT + 1;
        assert!(bank.validate().is_err());
        bank.active_mut()[1] = OscillatorSettings {
            detune_cents: -101,
            ..Default::default()
        };
        assert!(bank.validate().is_err());
    }

    #[test]
    fn soft_notes_attenuate_sensitive_layers_without_renormalizing_or_retriggering() {
        use crate::{looper::Velocity, synth::LiveKey};
        let mut bank = OscillatorBank::from(Waveform::Sine);
        bank.add(OscillatorSettings {
            harmonic: 2,
            velocity_sensitivity: 100.,
            ..Default::default()
        })
        .unwrap();
        let mut synth = Synth::new(1, bank, VoiceMode::Polyphonic);
        synth.set_envelope(Adsr::new(0., 0., 1., 0.));
        let soft = Velocity::new(48).unwrap();
        synth.start_live_note(
            LiveKey {
                syllable: None,
                id: 1,
                frequency: 440.,
                amplitude: 0.6,
                velocity: soft,
            },
            1.,
            RATE,
            None,
        );
        for i in 0..384 {
            if i == 128 {
                bank.active_mut()[1].velocity_sensitivity = 50.;
                synth.set_oscillators(bank);
            }
            if i == 256 {
                synth.set_held_velocity(1, Velocity::default(), 1.);
            }
            let v = if i < 256 { soft.gain() } else { 1. };
            let phase = TAU * 440. * f64::from(i) / f64::from(RATE);
            let upper = if i < 128 { v } else { (1. + v) / 2. };
            let expected = 0.6 * v * (phase.sin() + upper * (2. * phase).sin()) / 2.;
            assert!((synth.next_sample(RATE) - expected).abs() < 1e-11);
        }
    }

    #[test]
    fn piano_hammer_is_brief_and_preserves_the_string_levels() {
        let bank = InstrumentKind::Piano.preset().settings.oscillators;
        let scale = f64::from(bank.mix.gain)
            / bank
                .active()
                .iter()
                .map(|l| f64::from(l.level))
                .sum::<f64>();
        assert!((scale - 0.0058).abs() < 1e-8);
        let hammer = *bank.active().last().unwrap();
        assert_eq!(hammer.waveform, Waveform::FilteredNoise);
        assert_eq!(hammer.velocity_sensitivity, 100.);
        let mut isolated = OscillatorMixer::new(OscillatorBank::new(hammer));
        isolated.set_frequency(440.);
        let mut error = None;
        let mut energy = [0.; 2];
        for i in 0..RATE / 10 {
            let time = f64::from(i) / f64::from(RATE);
            let sample = isolated.sample(time, RATE, &mut error);
            energy[usize::from(i >= RATE / 20)] += sample * sample;
        }
        assert!(error.is_none());
        assert!(energy[0] > 0.);
        assert!(energy[1] < energy[0] * 0.05);
    }

    #[test]
    fn piano_has_a_fading_bright_attack() {
        let bank = InstrumentKind::Piano.preset().settings.oscillators;
        let strings = bank
            .active()
            .iter()
            .filter(|layer| layer.waveform == Waveform::Sine);
        assert_eq!(strings.clone().count(), 12);
        let unisons: Vec<_> = strings.filter(|layer| layer.harmonic == 1).collect();
        assert_eq!(unisons.len(), 3);
        assert!(bank.active()[..3].iter().all(|layer| layer.harmonic == 1));
        assert_eq!(unisons.iter().map(|layer| layer.level).sum::<f32>(), 100.);
        assert!(unisons.iter().any(|layer| layer.offset_hz < 0.));
        assert!(unisons.iter().any(|layer| layer.offset_hz > 0.));
        assert_eq!(
            serde_json::from_value::<OscillatorBank>(serde_json::to_value(bank).unwrap()).unwrap(),
            bank
        );
        let mut renderer = OscillatorMixer::new(bank);
        renderer.set_frequency(440.);
        let mut energy = [[(0., 0.); 2]; 2];
        for i in 0..=RATE + RATE / 10 {
            let time = f64::from(i) / f64::from(RATE);
            let sample = renderer.sample(time, RATE, &mut None);
            if i % RATE < RATE / 10 {
                for (bin, harmonic) in energy[(i / RATE) as usize].iter_mut().zip([1., 3.]) {
                    let phase = TAU * 440. * time * harmonic;
                    bin.0 += sample * phase.cos();
                    bin.1 += sample * phase.sin();
                }
            }
        }
        let [[early, bright], [late, dull]] = energy.map(|bins| bins.map(|(x, y)| x.hypot(y)));
        assert!(late > 0. && late < early * 0.5);
        assert!(bright / early > 0.1);
        assert!(dull / late < 0.07);
    }

    #[test]
    fn fixed_offset_and_harmonic_follow_note_changes_and_respect_nyquist() {
        let mut bank = OscillatorBank::new(OscillatorSettings {
            harmonic: 3,
            offset_hz: 2.,
            damping: 1.,
            ..Default::default()
        });
        bank.mix.decay = 1.;
        bank.mix.decay_per_khz = 2.;
        let mut renderer = OscillatorMixer::new(bank);
        renderer.set_frequency(100.);
        assert_eq!(renderer.lowest_position(), Some((302., 0.)));
        renderer.set_frequency(200.);
        assert_eq!(renderer.lowest_position(), Some((602., 0.)));
        renderer.set_frequency(100.);
        assert_eq!(renderer.sample(0., 604, &mut None), 0.);
        renderer.sample(0., 1208, &mut None);
        assert!((renderer.sample(1., 1208, &mut None) - 0.25 * (-1.2_f64).exp()).abs() < 1e-12);
    }
}
