//! The sounds a player uses for the instrument roles in a song.
use crate::{
    envelope::Adsr, live_engine::SynthSettings, presets::InstrumentKind, waveform::Waveform,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InstrumentSet {
    #[default]
    Standard,
    Mellow,
    Chiptune,
    MusicBox,
    Strings,
    ReedOrgan,
    Marimba,
}

impl InstrumentSet {
    pub fn name(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Mellow => "mellow",
            Self::Chiptune => "chiptune",
            Self::MusicBox => "music-box",
            Self::Strings => "strings",
            Self::ReedOrgan => "reed-organ",
            Self::Marimba => "marimba",
        }
    }

    pub fn sound(self, role: InstrumentKind) -> SynthSettings {
        let mut sound = role.preset().settings;
        (sound.waveform, sound.env) = match self {
            Self::Standard => return sound,
            Self::Mellow => mellow(role),
            Self::Chiptune => chiptune(role),
            Self::MusicBox => music_box(role),
            Self::Strings => strings(role),
            Self::ReedOrgan => reed_organ(role),
            Self::Marimba => marimba(role),
        };
        sound
    }
}

fn mellow(role: InstrumentKind) -> (Waveform, Adsr) {
    match role {
        InstrumentKind::Keys => (Waveform::Triangle, Adsr::new(0.02, 0.3, 0.55, 0.28)),
        InstrumentKind::Pluck | InstrumentKind::Guitar => {
            (Waveform::Sine, Adsr::new(0.004, 0.24, 0.15, 0.16))
        }
        InstrumentKind::Bass => (Waveform::Triangle, Adsr::new(0.01, 0.2, 0.65, 0.12)),
        InstrumentKind::Lead | InstrumentKind::LeadVoice => {
            (Waveform::Sine, Adsr::new(0.018, 0.16, 0.72, 0.22))
        }
        InstrumentKind::HarmonyVoice => (Waveform::Sine, Adsr::new(0.045, 0.22, 0.52, 0.26)),
        InstrumentKind::OohVoice | InstrumentKind::Pad => {
            (Waveform::Triangle, Adsr::new(0.22, 0.45, 0.60, 0.72))
        }
        InstrumentKind::Kick => (Waveform::Kick, Adsr::new(0.003, 0.18, 0.0, 0.08)),
        InstrumentKind::HiHat => (Waveform::FilteredNoise, Adsr::new(0.001, 0.035, 0.0, 0.015)),
        InstrumentKind::Snare => (Waveform::FilteredNoise, Adsr::new(0.002, 0.14, 0.0, 0.06)),
        InstrumentKind::NoiseTom => (Waveform::FilteredNoise, Adsr::new(0.006, 0.36, 0.0, 0.12)),
    }
}

fn chiptune(role: InstrumentKind) -> (Waveform, Adsr) {
    use InstrumentKind::*;
    match role {
        Keys | Pluck | Guitar => (Waveform::Square, Adsr::new(0.001, 0.09, 0.16, 0.035)),
        Lead | LeadVoice => (Waveform::Square, Adsr::new(0.002, 0.08, 0.53, 0.055)),
        Pad | HarmonyVoice | OohVoice => (Waveform::Triangle, Adsr::new(0.016, 0.14, 0.63, 0.09)),
        Bass => (Waveform::Triangle, Adsr::new(0.001, 0.09, 0.72, 0.04)),
        Kick => (Waveform::Kick, Adsr::new(0.001, 0.105, 0.0, 0.025)),
        Snare => (Waveform::WhiteNoise, Adsr::new(0.001, 0.075, 0.0, 0.018)),
        HiHat => (Waveform::WhiteNoise, Adsr::new(0.0, 0.022, 0.0, 0.008)),
        NoiseTom => (Waveform::FilteredNoise, Adsr::new(0.001, 0.105, 0.0, 0.03)),
    }
}

fn music_box(role: InstrumentKind) -> (Waveform, Adsr) {
    use InstrumentKind::*;
    match role {
        Keys | Pluck | Guitar => (Waveform::Sine, Adsr::new(0.001, 0.55, 0.0, 0.25)),
        Lead | LeadVoice => (Waveform::Triangle, Adsr::new(0.002, 0.7, 0.06, 0.3)),
        Pad | HarmonyVoice | OohVoice => (Waveform::Sine, Adsr::new(0.006, 0.92, 0.12, 0.42)),
        Bass => (Waveform::Sine, Adsr::new(0.002, 0.36, 0.1, 0.13)),
        Kick => (Waveform::Kick, Adsr::new(0.002, 0.14, 0.0, 0.035)),
        Snare => (Waveform::FilteredNoise, Adsr::new(0.003, 0.085, 0.0, 0.03)),
        HiHat => (Waveform::FilteredNoise, Adsr::new(0.001, 0.055, 0.0, 0.025)),
        NoiseTom => (Waveform::Triangle, Adsr::new(0.002, 0.29, 0.0, 0.15)),
    }
}

fn strings(role: InstrumentKind) -> (Waveform, Adsr) {
    use InstrumentKind::*;
    match role {
        Keys | Pluck | Guitar => (Waveform::Triangle, Adsr::new(0.008, 0.32, 0.12, 0.2)),
        Lead | LeadVoice => (Waveform::Sawtooth, Adsr::new(0.075, 0.22, 0.72, 0.28)),
        Pad | HarmonyVoice | OohVoice => (Waveform::Sawtooth, Adsr::new(0.18, 0.36, 0.52, 0.52)),
        Bass => (Waveform::Sawtooth, Adsr::new(0.045, 0.24, 0.64, 0.21)),
        Kick => (Waveform::Kick, Adsr::new(0.004, 0.26, 0.0, 0.1)),
        Snare => (Waveform::FilteredNoise, Adsr::new(0.012, 0.21, 0.0, 0.105)),
        HiHat => (Waveform::WhiteNoise, Adsr::new(0.008, 0.095, 0.0, 0.05)),
        NoiseTom => (Waveform::FilteredNoise, Adsr::new(0.018, 0.31, 0.0, 0.14)),
    }
}

fn reed_organ(role: InstrumentKind) -> (Waveform, Adsr) {
    use InstrumentKind::*;
    match role {
        Keys | Lead | LeadVoice => (Waveform::Square, Adsr::new(0.032, 0.12, 0.78, 0.075)),
        HarmonyVoice | Pad => (Waveform::Triangle, Adsr::new(0.07, 0.16, 0.9, 0.14)),
        OohVoice => (Waveform::Sine, Adsr::new(0.085, 0.16, 0.87, 0.17)),
        Pluck | Guitar => (Waveform::Sawtooth, Adsr::new(0.012, 0.14, 0.28, 0.08)),
        Bass => (Waveform::Sine, Adsr::new(0.024, 0.13, 0.88, 0.085)),
        Kick => (Waveform::Kick, Adsr::new(0.002, 0.21, 0.0, 0.065)),
        Snare => (Waveform::FilteredNoise, Adsr::new(0.009, 0.17, 0.0, 0.075)),
        HiHat => (Waveform::WhiteNoise, Adsr::new(0.005, 0.065, 0.0, 0.032)),
        NoiseTom => (Waveform::FilteredNoise, Adsr::new(0.009, 0.25, 0.0, 0.095)),
    }
}

fn marimba(role: InstrumentKind) -> (Waveform, Adsr) {
    use InstrumentKind::*;
    match role {
        Keys | Lead | LeadVoice => (Waveform::Sine, Adsr::new(0.002, 0.27, 0.0, 0.085)),
        Pluck | Guitar => (Waveform::Triangle, Adsr::new(0.001, 0.15, 0.0, 0.052)),
        Pad | HarmonyVoice | OohVoice => (Waveform::Sine, Adsr::new(0.005, 0.43, 0.0, 0.13)),
        Bass => (Waveform::Triangle, Adsr::new(0.003, 0.34, 0.0, 0.105)),
        Kick => (Waveform::Kick, Adsr::new(0.001, 0.12, 0.0, 0.028)),
        Snare => (Waveform::FilteredNoise, Adsr::new(0.001, 0.065, 0.0, 0.016)),
        HiHat => (Waveform::WhiteNoise, Adsr::new(0.001, 0.03, 0.0, 0.009)),
        NoiseTom => (Waveform::Sine, Adsr::new(0.002, 0.19, 0.0, 0.06)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_have_distinct_sounds_and_preserve_each_roles_register_and_mode() {
        for preset in crate::presets::synth_presets() {
            let standard = InstrumentSet::default().sound(preset.instrument);
            assert_eq!(standard, preset.settings);
            let sounds = [
                InstrumentSet::Standard,
                InstrumentSet::Mellow,
                InstrumentSet::Chiptune,
                InstrumentSet::MusicBox,
                InstrumentSet::Strings,
                InstrumentSet::ReedOrgan,
                InstrumentSet::Marimba,
            ]
            .map(|set| set.sound(preset.instrument));
            for (i, sound) in sounds.iter().enumerate() {
                sound.validate().unwrap();
                assert!(
                    !sounds[..i].contains(sound),
                    "duplicate sound for {:?}",
                    preset.instrument
                );
                assert_eq!(standard.octave_shift, sound.octave_shift);
                assert_eq!(standard.mode, sound.mode);
            }
        }
    }
}
