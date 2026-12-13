use crate::{content,live_engine::SynthSettings};
use std::{collections::BTreeMap,sync::OnceLock};

#[derive(Clone, Copy, Debug)]
pub struct SynthPreset {
    pub instrument: InstrumentKind,
    pub name: &'static str,
    pub description: &'static str,
    pub settings: SynthSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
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
    pub const ALL:[Self;14]={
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

    pub fn preset(self)->SynthPreset {
        let file=catalog().iter().find(|s|s.instrument==Some(self)).expect("validated instrument");
        SynthPreset{instrument:self,name:&file.name,description:&file.description,settings:file.settings.expect("validated sound")}
    }
}
pub fn synth_presets()->[SynthPreset;14]{InstrumentKind::ALL.map(InstrumentKind::preset)}

#[derive(serde::Serialize,serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoundFile {
    pub name:String,
    #[serde(default,skip_serializing_if="String::is_empty")]
    pub description:String,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub instrument:Option<InstrumentKind>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub settings:Option<SynthSettings>,
    /// A family can provide different patches for different instruments.
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub voices:Option<BTreeMap<InstrumentKind,SynthSettings>>,
}

impl SoundFile {
    pub fn read(dir:&str)->Result<Vec<Self>,String>{
        let files:Vec<Self>=content::read(dir)?;
        for file in &files {
            match (&file.settings,&file.voices){
                (Some(s),None)=>s.validate().map_err(|e|format!("{}: {e}",file.name))?,
                (None,Some(map)) if file.instrument.is_none()=>{
                    for s in map.values(){s.validate().map_err(|e|format!("{}: {e}",file.name))?;}
                }
                _=>return Err(format!("{} must define either a patch or a sound family",file.name)),
            }
        }
        Ok(files)
    }
}

static SOUNDS:OnceLock<Result<Vec<SoundFile>,String>>=OnceLock::new();
pub fn initialize()->Result<(),String>{
    SOUNDS.get_or_init(||{
        let files=SoundFile::read(content::SOUNDS)?;
        for kind in InstrumentKind::ALL {
            if files.iter().filter(|s|s.instrument==Some(kind)).count()!=1 {
                return Err(format!("Expected one default sound for {kind:?} in {}",content::SOUNDS));
            }
        }
        if !files.iter().any(|f|f.name=="standard" && f.voices.is_some()){
            return Err("Missing standard sound family".into());
        }
        Ok(files)
    }).as_ref().map(|_|()).map_err(Clone::clone)
}

pub(crate) fn catalog()->&'static [SoundFile] {
    initialize().expect("Invalid sound library");
    SOUNDS.get().unwrap().as_ref().unwrap()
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
