//! Runtime handles are cheap to copy. JSON references use stable library names.
use crate::{
    instrument::{DrumRange, Instrument},
    instrument_type::TrackRole,
    live_engine::SynthSettings,
    presets::{self, InstrumentKind},
    storage::drum_kits,
    synth::VoiceMode,
};
use std::{
    collections::BTreeMap,
    sync::{OnceLock, RwLock, RwLockReadGuard},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PitchedPreset(usize);

impl PitchedPreset {
    pub fn all() -> impl Iterator<Item = Self> {
        presets::catalog()
            .iter()
            .enumerate()
            .filter(|(_, s)| s.voices.is_some())
            .map(|(i, _)| Self(i))
    }
    pub fn name(self) -> &'static str {
        &presets::catalog()[self.0].name
    }
    fn sound(self, kind: InstrumentKind) -> Option<SynthSettings> {
        presets::catalog()[self.0]
            .voices
            .as_ref()?
            .get(&kind)
            .copied()
    }
}
impl std::str::FromStr for PitchedPreset {
    type Err = String;
    fn from_str(name: &str) -> Result<Self, String> {
        presets::library()?
            .iter()
            .position(|file| file.voices.is_some() && file.name == name)
            .map(Self)
            .ok_or_else(|| format!("Unknown sound family {name:?}"))
    }
}
impl TryFrom<String> for PitchedPreset {
    type Error = String;
    fn try_from(name: String) -> Result<Self, String> {
        name.parse()
    }
}
impl From<PitchedPreset> for String {
    fn from(p: PitchedPreset) -> String {
        p.name().into()
    }
}
impl Default for PitchedPreset {
    fn default() -> Self {
        "standard".parse().expect("validated standard family")
    }
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitFile {
    pub name: String,
    pub sounds: BTreeMap<InstrumentKind, SynthSettings>,
    #[serde(default)]
    pub pitches: BTreeMap<InstrumentKind, u8>,
    pub mappings: Vec<DrumRange>,
}

impl KitFile {
    pub fn validate(&self) -> Result<(), String> {
        Instrument::drum_kit(1, self.name.clone(), self.mappings.clone())?;
        for kind in InstrumentKind::ALL {
            let percussion = TrackRole::for_instrument(kind) == TrackRole::Percussion;
            if percussion != self.sounds.contains_key(&kind) {
                return Err(format!(
                    "Invalid drum component list for {} at {kind:?}",
                    self.name
                ));
            }
        }
        for (k, v) in &self.pitches {
            if !self.sounds.contains_key(k) || *v > 127 {
                return Err(format!("Invalid pitch for {k:?}"));
            }
        }
        for s in self.sounds.values() {
            s.validate()?;
        }
        Ok(())
    }
}

static KITS: OnceLock<Result<RwLock<Vec<KitFile>>, String>> = OnceLock::new();

fn kit_library() -> Result<&'static RwLock<Vec<KitFile>>, String> {
    KITS.get_or_init(|| {
        presets::library()?;
        let files = drum_kits::load(drum_kits::DIRECTORY)?;
        if !files.iter().any(|k| k.name == "acoustic") {
            return Err("Missing acoustic drum kit".into());
        }
        Ok(RwLock::new(files))
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Ensure both libraries are ready before deserializing character references.
pub fn initialize() -> Result<(), String> {
    kit_library().map(|_| ())
}

pub(crate) fn read_kits() -> Result<RwLockReadGuard<'static, Vec<KitFile>>, String> {
    kit_library()?
        .read()
        .map_err(|_| "Drum kit library lock poisoned".into())
}

// Existing handles are created only after the catalog is validated.
fn kits() -> RwLockReadGuard<'static, Vec<KitFile>> {
    read_kits().expect("Invalid drum kit library")
}

/// Kit settings are resolved when preparing the instruments, outside audio rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DrumKit(usize);
impl DrumKit {
    pub fn all() -> impl Iterator<Item = Self> {
        (0..kits().len()).map(Self)
    }
    pub fn name(self) -> String {
        kits()[self.0].name.clone()
    }
    pub fn definition(self) -> KitFile {
        kits()[self.0].clone()
    }
    pub fn register(file: KitFile) -> Result<Self, String> {
        file.validate()?;
        let mut files = kit_library()?
            .write()
            .map_err(|_| "Drum kit library lock poisoned")?;
        if let Some(i) = files.iter().position(|k| k.name == file.name) {
            files[i] = file;
            Ok(Self(i))
        } else {
            let i = files.len();
            files.push(file);
            Ok(Self(i))
        }
    }
    pub fn default_pitch(self, kind: InstrumentKind, key: u8) -> u8 {
        kits()[self.0].pitches.get(&kind).copied().unwrap_or(key)
    }
    fn sound(self, kind: InstrumentKind) -> Option<SynthSettings> {
        kits()[self.0].sounds.get(&kind).copied()
    }
}
impl std::str::FromStr for DrumKit {
    type Err = String;
    fn from_str(name: &str) -> Result<Self, String> {
        read_kits()?
            .iter()
            .position(|k| k.name == name)
            .map(Self)
            .ok_or_else(|| format!("Unknown drum kit {name:?}"))
    }
}
impl TryFrom<String> for DrumKit {
    type Error = String;
    fn try_from(name: String) -> Result<Self, String> {
        name.parse()
    }
}
impl From<DrumKit> for String {
    fn from(k: DrumKit) -> String {
        k.name()
    }
}
impl Default for DrumKit {
    fn default() -> Self {
        "acoustic".parse().expect("validated acoustic kit")
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PitchedVoice {
    pub preset: PitchedPreset,
    pub mode: Option<VoiceMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<SynthSettings>,
}

impl PitchedVoice {
    pub fn name(self) -> &'static str {
        if self.patch.is_some() {
            "custom"
        } else {
            self.preset.name()
        }
    }

    pub const fn new(preset: PitchedPreset, mode: VoiceMode) -> Self {
        Self {
            preset,
            mode: Some(mode),
            patch: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct InstrumentSet {
    pub lead: PitchedVoice,
    pub chordal: PitchedVoice,
    pub bass: PitchedVoice,
    pub drums: DrumKit,
}

impl InstrumentSet {
    pub fn with_pitched_preset(mut self, preset: PitchedPreset) -> Self {
        for voice in [&mut self.lead, &mut self.chordal, &mut self.bass] {
            voice.preset = preset;
            voice.patch = None;
        }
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
        if let Some(voice) = self.pitched_voice(role) {
            if let Some(patch) = voice.patch {
                return patch;
            }
            let mut sound = voice
                .preset
                .sound(kind)
                .unwrap_or_else(|| kind.preset().settings);
            if let Some(mode) = voice.mode {
                sound.mode = mode;
            }
            sound
        } else {
            self.drums
                .sound(kind)
                .unwrap_or_else(|| kind.preset().settings)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::waveform::Waveform;

    // Play short and sustained notes, including their release tails. Count some
    // extra energy above roughly 1.2 kHz so bright harmonics affect the trim.
    fn reference_energy(preset: PitchedPreset, kind: InstrumentKind) -> f64 {
        let sound = InstrumentSet::default()
            .with_pitched_preset(preset)
            .sound(kind, TrackRole::for_instrument(kind));
        let rate = 48_000;
        let mut energy = 0.0;
        for (pitch, duration_ms) in [(60, 250), (64, 500), (57, 750), (67, 1000)] {
            let mut synth = crate::synth::Synth::new(1, sound.waveform, sound.mode);
            synth.set_envelope(sound.env);
            let octaves = f64::from(pitch - 69) / 12.0 + f64::from(sound.octave_shift);
            synth.note_on(1, 440.0 * 2.0_f64.powf(octaves), sound.amplitude, 1.0, rate);
            let mut low = 0.0;
            let held = duration_ms * rate / 1000;
            for frame in 0..held + rate * 3 / 4 {
                if frame == held {
                    synth.note_off(1, 1.0, rate);
                }
                let sample = synth.next_sample(rate);
                low += 0.15 * (sample - low);
                energy += sample * sample + 4.0 * (sample - low).powi(2);
            }
        }
        energy
    }

    #[test]
    fn pitched_sounds_stay_within_two_db_of_the_piano_reference() {
        use InstrumentKind::*;
        for kind in [Keys, Guitar, LeadVoice, HarmonyVoice, Pad, OohVoice, Bass] {
            let reference = reference_energy("piano".parse::<PitchedPreset>().unwrap(), kind);
            for preset in [
                "mellow".parse::<PitchedPreset>().unwrap(),
                "strings".parse::<PitchedPreset>().unwrap(),
                "chiptune".parse::<PitchedPreset>().unwrap(),
                "music-box".parse::<PitchedPreset>().unwrap(),
                "reed-organ".parse::<PitchedPreset>().unwrap(),
                "marimba".parse::<PitchedPreset>().unwrap(),
            ] {
                let db = 10.0 * (reference_energy(preset, kind) / reference).log10();
                assert!(db.abs() <= 2.0, "{preset:?} {kind:?} differs by {db:.1} dB");
            }
        }
    }

    #[test]
    fn arrangement_roles_can_share_a_timbre_with_different_voice_modes() {
        let sounds = InstrumentSet {
            lead: PitchedVoice::new(
                "marimba".parse::<PitchedPreset>().unwrap(),
                VoiceMode::Legato,
            ),
            chordal: PitchedVoice::new(
                "marimba".parse::<PitchedPreset>().unwrap(),
                VoiceMode::Polyphonic,
            ),
            bass: PitchedVoice::new(
                "mellow".parse::<PitchedPreset>().unwrap(),
                VoiceMode::Monophonic,
            ),
            drums: "chiptune".parse::<DrumKit>().unwrap(),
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
                "standard".parse::<PitchedPreset>().unwrap(),
                "mellow".parse::<PitchedPreset>().unwrap(),
                "chiptune".parse::<PitchedPreset>().unwrap(),
                "music-box".parse::<PitchedPreset>().unwrap(),
                "strings".parse::<PitchedPreset>().unwrap(),
                "reed-organ".parse::<PitchedPreset>().unwrap(),
                "marimba".parse::<PitchedPreset>().unwrap(),
                "piano".parse::<PitchedPreset>().unwrap(),
            ];
            let sounds: Vec<_> = if preset.instrument.instrument_type().family
                == crate::instrument_type::Family::Percussion
            {
                [
                    "acoustic", "chiptune", "mallet", "room", "soft", "tight", "toy",
                ]
                .into_iter()
                .map(|name| name.parse::<DrumKit>().unwrap())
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
                            || voice != "standard".parse::<PitchedPreset>().unwrap()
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
