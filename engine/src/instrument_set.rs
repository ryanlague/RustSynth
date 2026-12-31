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
pub struct SoundId(usize);

impl SoundId {
    pub fn name(self) -> String {
        presets::catalog()[self.0].name.clone()
    }
    pub fn settings(self) -> SynthSettings {
        presets::catalog()[self.0].settings
    }
}
impl std::str::FromStr for SoundId {
    type Err = String;
    fn from_str(name: &str) -> Result<Self, String> {
        presets::library()?
            .iter()
            .position(|file| file.name == name)
            .map(Self)
            .ok_or_else(|| format!("Unknown sound {name:?}"))
    }
}
impl TryFrom<String> for SoundId {
    type Error = String;
    fn try_from(name: String) -> Result<Self, String> {
        name.parse()
    }
}
impl From<SoundId> for String {
    fn from(p: SoundId) -> String {
        p.name()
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
            if !self.sounds.contains_key(k) || *v > crate::constants::MIDI_MAX_PITCH {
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

pub(crate) fn swap_kits(files: Vec<KitFile>) -> Vec<KitFile> {
    std::mem::replace(&mut *kit_library().unwrap().write().unwrap(), files)
}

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
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PitchedVoice {
    pub preset: SoundId,
    pub mode: Option<VoiceMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<SynthSettings>,
    /// Optional pronunciation override for a referenced character sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phrase: Option<crate::phrase::Phrase>,
}

impl PitchedVoice {
    pub fn name(self) -> String {
        if self.patch.is_some() {
            "Custom".into()
        } else {
            self.preset.name()
        }
    }

    pub fn settings(self) -> SynthSettings {
        if let Some(patch) = self.patch {
            return patch;
        }
        let mut sound = self.preset.settings();
        if self.phrase.is_some() {
            sound.phrase = self.phrase;
        }
        if let Some(mode) = self.mode {
            sound.mode = mode;
        }
        sound
    }

    /// Keep the preset reference when only the pronunciation changes.
    pub fn set_settings(&mut self, settings: SynthSettings) {
        self.patch = None;
        self.phrase = None;
        let mut original = self.settings();
        if original == settings {
            return;
        }
        original.phrase = settings.phrase;
        if original == settings && settings.phrase.is_some() {
            self.phrase = settings.phrase;
        } else {
            self.patch = Some(settings);
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.patch.is_some() && self.phrase.is_some() {
            return Err(
                "Store the phrase inside the custom patch or on a referenced sound, not both"
                    .into(),
            );
        }
        self.settings().validate()
    }

    /// Keep the role’s playing mode when changing its sound.
    pub fn select(&mut self, name: &str, mut sound: SynthSettings) {
        let mode = self.settings().mode;
        // Sounds created or replaced during this session are newer than the startup catalog.
        if let Ok(id) = name.parse::<SoundId>()
            && id.settings() == sound
        {
            *self = Self::new(id, mode);
        } else {
            sound.mode = mode;
            self.phrase = None;
            self.patch = Some(sound);
        }
    }

    pub const fn new(preset: SoundId, mode: VoiceMode) -> Self {
        Self {
            preset,
            mode: Some(mode),
            patch: None,
            phrase: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "SavedSet")]
pub struct InstrumentSet {
    pub lead: PitchedVoice,
    pub chordal: PitchedVoice,
    pub bass: PitchedVoice,
    pub drums: DrumKit,
}

// Old character files and recovery snapshots refer to families by their lowercase IDs.
// Resolve these once at load time, using the sound each role previewed in Studio.
#[derive(serde::Deserialize)]
struct SavedSet {
    lead: SavedVoice,
    chordal: SavedVoice,
    bass: SavedVoice,
    drums: DrumKit,
}

#[derive(serde::Deserialize)]
struct SavedVoice {
    preset: String,
    mode: Option<VoiceMode>,
    patch: Option<SynthSettings>,
    phrase: Option<crate::phrase::Phrase>,
}

impl SavedVoice {
    fn resolve(self, role: TrackRole) -> Result<PitchedVoice, String> {
        use TrackRole::*;
        let name = match (self.preset.as_str(), role) {
            ("standard", Lead) => "Lead voice",
            ("standard", Chordal) => "Sine keys",
            ("standard", Bass) => "Bass",
            ("piano", _) => "Acoustic piano",
            ("marimba", Bass) => "Marimba bass",
            ("marimba", _) => "Marimba",
            ("reed-organ", Bass) => "Reed organ bass",
            ("reed-organ", _) => "Reed organ",
            ("chiptune", Lead) => "Chiptune lead",
            ("chiptune", Bass) => "Chiptune bass",
            ("chiptune", _) => "Chiptune",
            ("mellow", Lead) => "Mellow lead",
            ("mellow", Bass) => "Mellow bass",
            ("mellow", _) => "Mellow",
            ("music-box", Lead) => "Music box lead",
            ("music-box", Bass) => "Music box bass",
            ("music-box", _) => "Music box",
            ("strings", Lead) => "Strings lead",
            ("strings", Bass) => "Strings bass",
            ("strings", _) => "Strings",
            (name, _) => name,
        };
        let voice = PitchedVoice {
            preset: name.parse()?,
            mode: self.mode,
            patch: self.patch,
            phrase: self.phrase,
        };
        voice.validate()?;
        Ok(voice)
    }
}

impl TryFrom<SavedSet> for InstrumentSet {
    type Error = String;
    fn try_from(file: SavedSet) -> Result<Self, String> {
        Ok(Self {
            lead: file.lead.resolve(TrackRole::Lead)?,
            chordal: file.chordal.resolve(TrackRole::Chordal)?,
            bass: file.bass.resolve(TrackRole::Bass)?,
            drums: file.drums,
        })
    }
}

impl Default for InstrumentSet {
    fn default() -> Self {
        let voice = |kind: InstrumentKind| {
            let preset = kind.preset();
            PitchedVoice::new(
                preset.name.parse().expect("validated default sound"),
                preset.settings.mode,
            )
        };
        Self {
            lead: voice(InstrumentKind::LeadVoice),
            chordal: voice(InstrumentKind::Keys),
            bass: voice(InstrumentKind::Bass),
            drums: DrumKit::default(),
        }
    }
}

impl InstrumentSet {
    pub fn pitched_voice_mut(&mut self, role: TrackRole) -> Option<&mut PitchedVoice> {
        match role {
            TrackRole::Lead => Some(&mut self.lead),
            TrackRole::Chordal => Some(&mut self.chordal),
            TrackRole::Bass => Some(&mut self.bass),
            TrackRole::Percussion => None,
        }
    }

    pub fn pitched_voice(&self, role: TrackRole) -> Option<PitchedVoice> {
        match role {
            TrackRole::Lead => Some(self.lead),
            TrackRole::Chordal => Some(self.chordal),
            TrackRole::Bass => Some(self.bass),
            TrackRole::Percussion => None,
        }
    }

    pub fn sound(&self, kind: InstrumentKind, role: TrackRole) -> SynthSettings {
        if let Some(voice) = self.pitched_voice(role) {
            voice.settings()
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
    fn reference_energy(preset: SoundId) -> f64 {
        let sound = preset.settings();
        let rate = 48_000;
        let mut energy = 0.0;
        let notes = [(60, 250), (64, 500), (57, 750), (67, 1000)];
        // Compare every syllable using the same pitches and note lengths.
        let count = sound.phrase.as_ref().map_or(1, |p| p.steps().len());
        for step in 0..count {
            for (pitch, duration_ms) in notes {
                let mut synth = crate::synth::Synth::new(1, sound.oscillators, sound.mode);
                synth.set_envelope(sound.env);
                synth.set_tone(sound.filter, sound.body_resonance, sound.step(step));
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
        }
        energy / count as f64
    }

    #[test]
    fn pitched_sounds_stay_within_two_db_of_the_piano_reference() {
        let reference = reference_energy("Acoustic piano".parse().unwrap());
        for file in presets::catalog().iter().filter(|s| s.instrument.is_none()) {
            let db = 10.0 * (reference_energy(file.name.parse().unwrap()) / reference).log10();
            assert!(db.abs() <= 2.0, "{} differs by {db:.1} dB", file.name);
        }
    }

    #[test]
    fn arrangement_roles_can_share_a_timbre_with_different_voice_modes() {
        let sounds = InstrumentSet {
            lead: PitchedVoice::new("Marimba".parse::<SoundId>().unwrap(), VoiceMode::Legato),
            chordal: PitchedVoice::new(
                "Marimba".parse::<SoundId>().unwrap(),
                VoiceMode::Polyphonic,
            ),
            bass: PitchedVoice::new(
                "Mellow bass".parse::<SoundId>().unwrap(),
                VoiceMode::Monophonic,
            ),
            drums: "chiptune".parse::<DrumKit>().unwrap(),
        };
        let lead = sounds.sound(InstrumentKind::Guitar, TrackRole::Lead);
        let chordal = sounds.sound(InstrumentKind::Guitar, TrackRole::Chordal);
        assert_eq!(
            (lead.oscillators.first_waveform(), lead.env),
            (chordal.oscillators.first_waveform(), chordal.env)
        );
        assert_eq!(lead.mode, VoiceMode::Legato);
        assert_eq!(chordal.mode, VoiceMode::Polyphonic);
        assert_eq!(
            sounds.sound(InstrumentKind::Guitar, TrackRole::Bass).mode,
            VoiceMode::Monophonic
        );
        assert_eq!(
            sounds
                .sound(InstrumentKind::Kick, TrackRole::Percussion)
                .oscillators
                .first_waveform(),
            Waveform::Kick
        );
        assert_eq!(
            sounds
                .sound(InstrumentKind::Snare, TrackRole::Percussion)
                .oscillators
                .first_waveform(),
            Waveform::WhiteNoise
        );
    }

    #[test]
    fn older_drafts_resolve_each_role_once_and_preserve_edits() {
        let set = crate::storage::characters::get("Linnet")
            .unwrap()
            .instruments;
        let mut saved = serde_json::to_value(set).unwrap();
        for role in ["lead", "chordal", "bass"] {
            saved[role]["preset"] = "piano".into();
        }
        assert_eq!(
            serde_json::from_value::<InstrumentSet>(saved.clone()).unwrap(),
            set
        );
        saved["lead"]["preset"] = "strings".into();
        saved["chordal"]["preset"] = "strings".into();
        let restored: InstrumentSet = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.lead.name(), "Strings lead");
        assert_eq!(restored.chordal.name(), "Strings");
        assert_eq!(restored.bass, set.bass);
    }

    #[test]
    fn pronunciation_edits_preserve_preset_links_and_round_trip() {
        let mut set = crate::storage::characters::get("Nightingale")
            .unwrap()
            .instruments;
        let original = set.lead;
        let mut sound = original.settings();
        sound.phrase.as_mut().unwrap().remove(0).unwrap();
        set.lead.set_settings(sound);
        assert!(set.lead.patch.is_none());
        assert_eq!(set.lead.settings(), sound);
        let restored: InstrumentSet = serde_json::from_value(serde_json::json!(set)).unwrap();
        assert_eq!(restored, set);
        sound.amplitude *= 0.5;
        set.lead.set_settings(sound);
        assert_eq!(set.lead.patch, Some(sound));
        assert_eq!(set.lead.phrase, None);
        set.lead.set_settings(original.settings());
        assert_eq!(set.lead, original);
    }

    #[test]
    fn every_pitched_track_uses_only_its_assigned_role() {
        for character in crate::storage::characters::catalog().iter() {
            let set = character.instruments;
            for (role, voice) in [
                (TrackRole::Lead, set.lead),
                (TrackRole::Chordal, set.chordal),
                (TrackRole::Bass, set.bass),
            ] {
                for kind in InstrumentKind::ALL {
                    assert_eq!(set.sound(kind, role), voice.settings());
                }
            }
        }
    }

    #[test]
    fn kits_keep_distinct_sounds_for_each_drum() {
        for preset in crate::presets::synth_presets() {
            if TrackRole::for_instrument(preset.instrument) != TrackRole::Percussion {
                continue;
            }
            let mut sounds = Vec::new();
            for name in [
                "acoustic", "chiptune", "mallet", "room", "soft", "tight", "toy",
            ] {
                let set = InstrumentSet {
                    drums: name.parse().unwrap(),
                    ..Default::default()
                };
                let sound = set.sound(preset.instrument, TrackRole::Percussion);
                sound.validate().unwrap();
                assert!(!sounds.contains(&sound));
                assert_eq!(sound.octave_shift, 0);
                assert_eq!(sound.mode, preset.settings.mode);
                sounds.push(sound);
            }
        }
    }
}
