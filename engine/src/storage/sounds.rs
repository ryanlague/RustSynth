use super::file_system;
use crate::{
    live_engine::SynthSettings,
    presets::{self, SoundFile},
};
use std::collections::BTreeMap;

pub const DIRECTORY: &str = "data/sounds";

/// Names of sounds available to the running player.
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
        .map(|file| (file.name, file.settings))
        .collect()
}

pub fn save(dir: &str, name: &str, patch: SynthSettings) -> Result<Patches, String> {
    patch.validate()?;
    let mut files = load(dir)?;
    let file = match files.iter_mut().find(|file| file.name == name) {
        Some(existing) => {
            existing.settings = patch;
            existing
        }
        None => files.push_mut(SoundFile {
            name: name.into(),
            instrument: None,
            description: String::new(),
            settings: patch,
        }),
    };
    file_system::save(dir, name, file)?;
    Ok(collect_patches(files))
}

pub fn load(dir: &str) -> Result<Vec<SoundFile>, String> {
    let files: Vec<SoundFile> = file_system::read(dir)?;
    for file in &files {
        file.settings
            .validate()
            .map_err(|e| format!("{}: {e}", file.name))?;
    }
    Ok(files)
}
