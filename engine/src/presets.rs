use crate::{envelope::Adsr, live_engine::SynthSettings, synth::VoiceMode, waveform::Waveform};

#[derive(Clone, Copy, Debug)]
pub struct SynthPreset {
    pub instrument: InstrumentKind,
    pub name: &'static str,
    pub description: &'static str,
    pub settings: SynthSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstrumentKind {
    Keys,
    Piano,
    Pluck,
    Pad,
    Bass,
    Lead,
    Kick,
    HiHat,
    Snare,
    NoiseTom,
    Guitar,
    LeadVoice,
    HarmonyVoice,
    OohVoice,
}

impl InstrumentKind {
    pub fn preset(self) -> SynthPreset {
        use VoiceMode::{Legato, Monophonic, Polyphonic};
        use Waveform::{FilteredNoise, Kick, Sawtooth, Sine, Square, Triangle, WhiteNoise};
        let (name, description, waveform, mode, octave_shift, env) = match self {
            Self::Keys => (
                "Sine keys",
                "A clean, sustained sine tone.",
                Sine,
                Polyphonic,
                0,
                Adsr::default(),
            ),
            Self::Piano => (
                "Acoustic piano",
                "A struck piano string with a bright attack and a gently fading resonance.",
                Waveform::Piano,
                Polyphonic,
                0,
                Adsr::new(0.002, 0.28, 0.73, 0.24),
            ),
            Self::Pluck => (
                "Pluck",
                "A short triangle pluck that decays even while held.",
                Triangle,
                Polyphonic,
                0,
                Adsr::new(0.001, 0.22, 0.0, 0.08),
            ),
            Self::Pad => (
                "Soft pad",
                "A gentle fade-in with a long release.",
                Sine,
                Polyphonic,
                0,
                Adsr::new(0.45, 0.5, 0.75, 1.1),
            ),
            Self::Bass => (
                "Bass",
                "A monophonic sawtooth that starts two octaves lower.",
                Sawtooth,
                Monophonic,
                -2,
                Adsr::new(0.004, 0.18, 0.55, 0.1),
            ),
            Self::Lead => (
                "Lead",
                "A square-wave lead with connected legato notes.",
                Square,
                Legato,
                1,
                Adsr::new(0.008, 0.12, 0.65, 0.16),
            ),
            Self::Kick => (
                "Kick",
                "A low sine hit with a fast downward pitch sweep. Keys change the body pitch.",
                Kick,
                Polyphonic,
                -2,
                Adsr::new(0.001, 0.32, 0.0, 0.12),
            ),
            Self::HiHat => (
                "Hi-hat",
                "A very short burst of broadband noise.",
                WhiteNoise,
                Polyphonic,
                0,
                Adsr::new(0.0, 0.04, 0.0, 0.01),
            ),
            Self::Snare => (
                "Snare",
                "A longer noise burst with a fast attack.",
                WhiteNoise,
                Polyphonic,
                0,
                Adsr::new(0.001, 0.16, 0.0, 0.04),
            ),
            Self::NoiseTom => (
                "Noise tom",
                "A filtered-noise hit; keys change its center frequency.",
                FilteredNoise,
                Polyphonic,
                0,
                Adsr::new(0.001, 0.24, 0.0, 0.08),
            ),
            Self::Guitar => (
                "Guitar",
                "A picked triangle tone.",
                Triangle,
                Polyphonic,
                0,
                Adsr::new(0.002, 0.18, 0.32, 0.12),
            ),
            Self::LeadVoice => (
                "Lead voice",
                "A clear sustained melody voice.",
                Triangle,
                Polyphonic,
                0,
                Adsr::new(0.001, 0.22, 0.49, 0.2),
            ),
            Self::HarmonyVoice => (
                "Harmony voice",
                "A softer supporting voice.",
                Triangle,
                Polyphonic,
                0,
                Adsr::new(0.025, 0.20, 0.42, 0.18),
            ),
            Self::OohVoice => (
                "Ooh voice",
                "A rounded vowel-like backing tone.",
                Sine,
                Polyphonic,
                0,
                Adsr::new(0.10, 0.28, 0.70, 0.35),
            ),
        };
        SynthPreset {
            instrument: self,
            name,
            description,
            settings: SynthSettings {
                amplitude: crate::config::LIVE_NOTE_AMPLITUDE,
                octave_shift,
                waveform,
                mode,
                env,
            },
        }
    }
}

pub fn synth_presets() -> [SynthPreset; 14] {
    use InstrumentKind::*;
    [
        Keys,
        Pluck,
        Pad,
        Bass,
        Lead,
        Kick,
        HiHat,
        Snare,
        NoiseTom,
        Guitar,
        LeadVoice,
        HarmonyVoice,
        OohVoice,
        Piano,
    ]
    .map(InstrumentKind::preset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_have_unique_names_and_fit_the_editable_control_ranges() {
        let presets = synth_presets();
        for (index, preset) in presets.iter().enumerate() {
            assert!(!preset.name.is_empty());
            assert!(!preset.description.is_empty());
            assert!(
                presets[..index]
                    .iter()
                    .all(|other| other.name != preset.name)
            );
            let env = preset.settings.env;
            assert!((0.0..=2.0).contains(&env.attack_sec()));
            assert!((0.0..=2.0).contains(&env.decay_sec()));
            assert!((0.0..=1.0).contains(&env.sustain_level()));
            assert!((0.0..=3.0).contains(&env.release_sec()));
        }
        for preset in presets
            .iter()
            .filter(|preset| matches!(preset.name, "Pluck" | "Hi-hat" | "Snare" | "Noise tom"))
        {
            assert_eq!(preset.settings.env.gain(1.0, f64::INFINITY), 0.0);
        }
    }
}
