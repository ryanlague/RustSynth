use crate::{live_engine::SynthSettings, storage::sounds};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Clone, Debug)]
pub struct SynthPreset {
    pub instrument: InstrumentKind,
    pub name: String,
    pub description: String,
    pub settings: SynthSettings,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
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
    pub const ALL: [Self; 14] = {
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
    };

    pub fn preset(self) -> SynthPreset {
        let files = catalog();
        let file = files
            .iter()
            .find(|s| s.instrument == Some(self))
            .expect("validated instrument");
        SynthPreset {
            instrument: self,
            name: file.name.clone(),
            description: file.description.clone(),
            settings: file.settings,
        }
    }
}
pub fn synth_presets() -> [SynthPreset; InstrumentKind::ALL.len()] {
    InstrumentKind::ALL.map(InstrumentKind::preset)
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoundFile {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument: Option<InstrumentKind>,
    pub settings: SynthSettings,
}

type Sounds = Arc<Vec<SoundFile>>;
static SOUNDS: OnceLock<Result<RwLock<Sounds>, String>> = OnceLock::new();

pub(crate) fn load_sounds() -> Result<Sounds, String> {
    let files = sounds::load(sounds::DIRECTORY)?;
    for kind in InstrumentKind::ALL {
        if files.iter().filter(|s| s.instrument == Some(kind)).count() != 1 {
            return Err(format!(
                "Expected one default sound for {kind:?} in {}",
                sounds::DIRECTORY
            ));
        }
    }
    Ok(Arc::new(files))
}
fn store() -> Result<&'static RwLock<Sounds>, String> {
    SOUNDS
        .get_or_init(|| load_sounds().map(RwLock::new))
        .as_ref()
        .map_err(Clone::clone)
}
pub(crate) fn library() -> Result<Sounds, String> {
    Ok(store()?.read().unwrap().clone())
}
pub(crate) fn catalog() -> Sounds {
    library().expect("Invalid sound library")
}
pub(crate) fn swap(files: Sounds) -> Sounds {
    std::mem::replace(&mut *store().unwrap().write().unwrap(), files)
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
        for preset in presets.iter().filter(|preset| {
            matches!(
                preset.name.as_str(),
                "Pluck" | "Hi-hat" | "Snare" | "Noise tom"
            )
        }) {
            assert_eq!(preset.settings.env.gain(1.0, f64::INFINITY), 0.0);
        }
    }
}
