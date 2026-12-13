use super::file_system;
use crate::{
    live_engine::SynthSettings,
    presets::{self, SoundFile},
};
use std::collections::BTreeMap;

pub const DIRECTORY: &str = "data/sounds";

/// The active sound catalog includes both individual patches and families.
pub fn names() -> Result<Vec<String>, String> {
    Ok(super::sorted_names(
        presets::library()?.iter().map(|sound| sound.name.clone()),
    ))
}

pub fn get(name: &str) -> Result<SoundFile, String> {
    load(DIRECTORY)?
        .into_iter()
        .find(|entry| entry.name == name)
        .ok_or_else(|| format!("Unknown sound {name:?}"))
}

pub type Patches = BTreeMap<String, SynthSettings>;

pub fn patches(dir: &str) -> Result<Patches, String> {
    Ok(collect_patches(load(dir)?))
}

fn collect_patches(files: Vec<SoundFile>) -> Patches {
    files
        .into_iter()
        .filter_map(|file| file.settings.map(|settings| (file.name, settings)))
        .collect()
}

pub fn save(dir: &str, name: &str, patch: SynthSettings) -> Result<Patches, String> {
    patch.validate()?;
    let mut files = load(dir)?;
    let file = match files.iter_mut().find(|file| file.name == name) {
        Some(existing) => existing,
        None => files.push_mut(SoundFile {
            name: name.into(),
            instrument: None,
            description: String::new(),
            settings: None,
            voices: None,
        }),
    };
    if file.voices.is_some() {
        return Err("That name belongs to a sound family. Choose a separate patch name.".into());
    }
    file.settings = Some(patch);
    file_system::save(dir, name, file)?;
    Ok(collect_patches(files))
}

pub fn load(dir: &str) -> Result<Vec<SoundFile>, String> {
    let files: Vec<SoundFile> = file_system::read(dir)?;
    for file in &files {
        match (&file.settings, &file.voices) {
            (Some(s), None) => s.validate().map_err(|e| format!("{}: {e}", file.name))?,
            (None, Some(map)) if file.instrument.is_none() => {
                for s in map.values() {
                    s.validate().map_err(|e| format!("{}: {e}", file.name))?;
                }
            }
            _ => {
                return Err(format!(
                    "{} must define either a patch or a sound family",
                    file.name
                ));
            }
        }
    }
    Ok(files)
}
