//! The sounds a player uses for the instrument roles in a song.
use crate::{
    envelope::Adsr, instrument_type::TrackRole, live_engine::SynthSettings,
    presets::InstrumentKind, synth::VoiceMode, waveform::Waveform,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PitchedPreset {
    #[default]
    Standard,
    Mellow,
    Chiptune,
    MusicBox,
    Strings,
    ReedOrgan,
    Marimba,
    Piano,
}

impl PitchedPreset {
    pub fn name(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Mellow => "mellow",
            Self::Chiptune => "chiptune",
            Self::MusicBox => "music-box",
            Self::Strings => "strings",
            Self::ReedOrgan => "reed-organ",
            Self::Marimba => "marimba",
            Self::Piano => "piano",
        }
    }

    fn sound(self, kind: InstrumentKind) -> Option<(Waveform, Adsr)> {
        match self {
            Self::Standard => None,
            Self::Mellow => mellow(kind),
            Self::Chiptune => chiptune(kind),
            Self::MusicBox => music_box(kind),
            Self::Strings => strings(kind),
            Self::ReedOrgan => reed_organ(kind),
            Self::Marimba => marimba(kind),
            Self::Piano => {
                let piano = InstrumentKind::Piano.preset().settings;
                Some((piano.waveform, piano.env))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrumKit {
    #[default]
    Acoustic,
    Soft,
    Chiptune,
    Toy,
    Room,
    Tight,
    Mallet,
}

impl DrumKit {
    pub const ALL: [Self; 7] = [
        Self::Acoustic,
        Self::Soft,
        Self::Chiptune,
        Self::Toy,
        Self::Room,
        Self::Tight,
        Self::Mallet,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Acoustic => "acoustic",
            Self::Soft => "soft",
            Self::Chiptune => "chiptune",
            Self::Toy => "toy",
            Self::Room => "room",
            Self::Tight => "tight",
            Self::Mallet => "mallet",
        }
    }

    /// Filtered hats need a bright noise band, independent of their trigger key.
    pub(crate) fn default_pitch(self, kind: InstrumentKind, key: u8) -> u8 {
        match (self, kind) {
            (Self::Soft | Self::Toy, InstrumentKind::HiHat) => 119, // B8, about 7.9 kHz
            _ => key,
        }
    }

    fn sound(self, kind: InstrumentKind) -> Option<(Waveform, Adsr)> {
        // Each kit lists kick, snare, hi-hat, and tom in that order.
        let sounds = match self {
            Self::Acoustic => return None,
            Self::Soft => [
                (Waveform::Kick, Adsr::new(0.003, 0.18, 0.0, 0.08)),
                (Waveform::FilteredNoise, Adsr::new(0.002, 0.14, 0.0, 0.06)),
                (Waveform::FilteredNoise, Adsr::new(0.001, 0.035, 0.0, 0.015)),
                (Waveform::FilteredNoise, Adsr::new(0.006, 0.36, 0.0, 0.12)),
            ],
            Self::Chiptune => [
                (Waveform::Kick, Adsr::new(0.001, 0.105, 0.0, 0.025)),
                (Waveform::WhiteNoise, Adsr::new(0.001, 0.075, 0.0, 0.018)),
                (Waveform::WhiteNoise, Adsr::new(0.0, 0.022, 0.0, 0.008)),
                (Waveform::FilteredNoise, Adsr::new(0.001, 0.105, 0.0, 0.03)),
            ],
            Self::Toy => [
                (Waveform::Kick, Adsr::new(0.002, 0.14, 0.0, 0.035)),
                (Waveform::WhiteNoise, Adsr::new(0.001, 0.12, 0.0, 0.035)),
                (Waveform::FilteredNoise, Adsr::new(0.001, 0.055, 0.0, 0.025)),
                (Waveform::Triangle, Adsr::new(0.002, 0.29, 0.0, 0.15)),
            ],
            Self::Room => [
                (Waveform::Kick, Adsr::new(0.004, 0.26, 0.0, 0.1)),
                (Waveform::FilteredNoise, Adsr::new(0.012, 0.21, 0.0, 0.105)),
                (Waveform::WhiteNoise, Adsr::new(0.008, 0.095, 0.0, 0.05)),
                (Waveform::FilteredNoise, Adsr::new(0.018, 0.31, 0.0, 0.14)),
            ],
            Self::Tight => [
                (Waveform::Kick, Adsr::new(0.002, 0.21, 0.0, 0.065)),
                (Waveform::FilteredNoise, Adsr::new(0.009, 0.17, 0.0, 0.075)),
                (Waveform::WhiteNoise, Adsr::new(0.005, 0.065, 0.0, 0.032)),
                (Waveform::FilteredNoise, Adsr::new(0.009, 0.25, 0.0, 0.095)),
            ],
            Self::Mallet => [
                (Waveform::Kick, Adsr::new(0.001, 0.12, 0.0, 0.028)),
                (Waveform::FilteredNoise, Adsr::new(0.001, 0.065, 0.0, 0.016)),
                (Waveform::WhiteNoise, Adsr::new(0.001, 0.03, 0.0, 0.009)),
                (Waveform::Sine, Adsr::new(0.002, 0.19, 0.0, 0.06)),
            ],
        };
        let index = match kind {
            InstrumentKind::Kick => 0,
            InstrumentKind::Snare => 1,
            InstrumentKind::HiHat => 2,
            InstrumentKind::NoiseTom => 3,
            _ => return None,
        };
        Some(sounds[index])
    }
}

impl std::str::FromStr for DrumKit {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kit| kit.name() == name)
            .ok_or_else(|| {
                format!(
                    "Choose a drum kit from {}",
                    Self::ALL.map(Self::name).join(", ")
                )
            })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PitchedVoice {
    pub preset: PitchedPreset,
    pub mode: Option<VoiceMode>,
}

impl PitchedVoice {
    pub const fn new(preset: PitchedPreset, mode: VoiceMode) -> Self {
        Self {
            preset,
            mode: Some(mode),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InstrumentSet {
    pub lead: PitchedVoice,
    pub chordal: PitchedVoice,
    pub bass: PitchedVoice,
    pub drums: DrumKit,
}

impl InstrumentSet {
    pub fn with_pitched_preset(mut self, preset: PitchedPreset) -> Self {
        self.lead.preset = preset;
        self.chordal.preset = preset;
        self.bass.preset = preset;
        self
    }

    pub fn pitched_voice(self, role: TrackRole) -> Option<PitchedVoice> {
        match role {
            TrackRole::Lead => Some(self.lead),
            TrackRole::Chordal => Some(self.chordal),
            TrackRole::Bass => Some(self.bass),
            TrackRole::Percussion => None,
        }
    }

    pub fn sound(self, kind: InstrumentKind, role: TrackRole) -> SynthSettings {
        let mut sound = kind.preset().settings;
        let variation = if let Some(voice) = self.pitched_voice(role) {
            if let Some(mode) = voice.mode {
                sound.mode = mode;
            }
            voice.preset.sound(kind)
        } else {
            self.drums.sound(kind)
        };
        if let Some((waveform, env)) = variation {
            sound.waveform = waveform;
            sound.env = env;
        }
        sound
    }
}

fn mellow(kind: InstrumentKind) -> Option<(Waveform, Adsr)> {
    Some(match kind {
        InstrumentKind::Keys | InstrumentKind::Piano => {
            (Waveform::Triangle, Adsr::new(0.02, 0.3, 0.55, 0.28))
        }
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
        _ => return None,
    })
}

fn chiptune(kind: InstrumentKind) -> Option<(Waveform, Adsr)> {
    use InstrumentKind::*;
    Some(match kind {
        Keys | Piano | Pluck | Guitar => (Waveform::Square, Adsr::new(0.001, 0.09, 0.16, 0.035)),
        Lead | LeadVoice => (Waveform::Square, Adsr::new(0.002, 0.08, 0.53, 0.055)),
        Pad | HarmonyVoice | OohVoice => (Waveform::Triangle, Adsr::new(0.016, 0.14, 0.63, 0.09)),
        Bass => (Waveform::Triangle, Adsr::new(0.001, 0.09, 0.72, 0.04)),
        _ => return None,
    })
}

fn music_box(kind: InstrumentKind) -> Option<(Waveform, Adsr)> {
    use InstrumentKind::*;
    Some(match kind {
        Keys | Piano | Pluck | Guitar => (Waveform::Sine, Adsr::new(0.001, 0.55, 0.0, 0.25)),
        Lead | LeadVoice => (Waveform::Triangle, Adsr::new(0.002, 0.7, 0.06, 0.3)),
        Pad | HarmonyVoice | OohVoice => (Waveform::Sine, Adsr::new(0.006, 0.92, 0.12, 0.42)),
        Bass => (Waveform::Sine, Adsr::new(0.002, 0.36, 0.1, 0.13)),
        _ => return None,
    })
}

fn strings(kind: InstrumentKind) -> Option<(Waveform, Adsr)> {
    use InstrumentKind::*;
    Some(match kind {
        Keys | Piano | Pluck | Guitar => (Waveform::Triangle, Adsr::new(0.008, 0.32, 0.12, 0.2)),
        Lead | LeadVoice => (Waveform::Sawtooth, Adsr::new(0.075, 0.22, 0.72, 0.28)),
        Pad | HarmonyVoice | OohVoice => (Waveform::Sawtooth, Adsr::new(0.18, 0.36, 0.52, 0.52)),
        Bass => (Waveform::Sawtooth, Adsr::new(0.045, 0.24, 0.64, 0.21)),
        _ => return None,
    })
}

fn reed_organ(kind: InstrumentKind) -> Option<(Waveform, Adsr)> {
    use InstrumentKind::*;
    Some(match kind {
        Keys | Piano | Lead | LeadVoice => (Waveform::Square, Adsr::new(0.032, 0.12, 0.78, 0.075)),
        HarmonyVoice | Pad => (Waveform::Triangle, Adsr::new(0.07, 0.16, 0.9, 0.14)),
        OohVoice => (Waveform::Sine, Adsr::new(0.085, 0.16, 0.87, 0.17)),
        Pluck | Guitar => (Waveform::Sawtooth, Adsr::new(0.012, 0.14, 0.28, 0.08)),
        Bass => (Waveform::Sine, Adsr::new(0.024, 0.13, 0.88, 0.085)),
        _ => return None,
    })
}

fn marimba(kind: InstrumentKind) -> Option<(Waveform, Adsr)> {
    use InstrumentKind::*;
    Some(match kind {
        Keys | Piano | Lead | LeadVoice => (Waveform::Sine, Adsr::new(0.002, 0.27, 0.0, 0.085)),
        Pluck | Guitar => (Waveform::Triangle, Adsr::new(0.001, 0.15, 0.0, 0.052)),
        Pad | HarmonyVoice | OohVoice => (Waveform::Sine, Adsr::new(0.005, 0.43, 0.0, 0.13)),
        Bass => (Waveform::Triangle, Adsr::new(0.003, 0.34, 0.0, 0.105)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrangement_roles_can_share_a_timbre_with_different_voice_modes() {
        let sounds = InstrumentSet {
            lead: PitchedVoice::new(PitchedPreset::Marimba, VoiceMode::Legato),
            chordal: PitchedVoice::new(PitchedPreset::Marimba, VoiceMode::Polyphonic),
            bass: PitchedVoice::new(PitchedPreset::Mellow, VoiceMode::Monophonic),
            drums: DrumKit::Chiptune,
        };
        let lead = sounds.sound(InstrumentKind::Guitar, TrackRole::Lead);
        let chordal = sounds.sound(InstrumentKind::Guitar, TrackRole::Chordal);
        assert_eq!((lead.waveform, lead.env), (chordal.waveform, chordal.env));
        assert_eq!(lead.mode, VoiceMode::Legato);
        assert_eq!(chordal.mode, VoiceMode::Polyphonic);
        assert_eq!(
            sounds.sound(InstrumentKind::Guitar, TrackRole::Bass).mode,
            VoiceMode::Monophonic
        );
        assert_eq!(
            sounds
                .sound(InstrumentKind::Kick, TrackRole::Percussion)
                .waveform,
            Waveform::Kick
        );
        assert_eq!(
            sounds
                .sound(InstrumentKind::Snare, TrackRole::Percussion)
                .waveform,
            Waveform::WhiteNoise
        );
    }

    #[test]
    fn sets_have_distinct_sounds_and_preserve_each_roles_register_and_mode() {
        for preset in crate::presets::synth_presets() {
            let role = TrackRole::for_instrument(preset.instrument);
            let standard = InstrumentSet::default().sound(preset.instrument, role);
            assert_eq!(standard, preset.settings);
            let pitched = [
                PitchedPreset::Standard,
                PitchedPreset::Mellow,
                PitchedPreset::Chiptune,
                PitchedPreset::MusicBox,
                PitchedPreset::Strings,
                PitchedPreset::ReedOrgan,
                PitchedPreset::Marimba,
                PitchedPreset::Piano,
            ];
            let sounds: Vec<_> = if preset.instrument.instrument_type().family
                == crate::instrument_type::Family::Percussion
            {
                DrumKit::ALL
                    .into_iter()
                    .map(|drums| {
                        InstrumentSet {
                            drums,
                            ..Default::default()
                        }
                        .sound(preset.instrument, role)
                    })
                    .collect()
            } else {
                pitched
                    .into_iter()
                    // Standard already uses the piano sound for piano tracks.
                    .filter(|&voice| {
                        preset.instrument != InstrumentKind::Piano
                            || voice != PitchedPreset::Standard
                    })
                    .map(|pitched| {
                        InstrumentSet::default()
                            .with_pitched_preset(pitched)
                            .sound(preset.instrument, role)
                    })
                    .collect()
            };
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
