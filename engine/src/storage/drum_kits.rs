use super::file_system;
use crate::instrument_set::{KitFile, read_kits};

pub const DIRECTORY: &str = "data/drum_kits";

/// Includes kits registered since startup.
pub fn names() -> Result<Vec<String>, String> {
    let kits = read_kits()?;
    Ok(super::sorted_names(kits.iter().map(|kit| kit.name.clone())))
}

/// Studio can also browse files added outside the running program.
pub fn saved_names() -> Result<Vec<String>, String> {
    Ok(super::sorted_names(
        load(DIRECTORY)?.into_iter().map(|kit| kit.name),
    ))
}

pub fn get(name: &str) -> Result<KitFile, String> {
    load(DIRECTORY)?
        .into_iter()
        .find(|entry| entry.name == name)
        .ok_or_else(|| format!("Unknown drum kit {name:?}"))
}

pub fn save(dir: &str, kit: &KitFile) -> Result<(), String> {
    kit.validate()?;
    file_system::save(dir, &kit.name, kit)
}

pub fn load(dir: &str) -> Result<Vec<KitFile>, String> {
    let files: Vec<KitFile> = file_system::read(dir)?;
    for file in &files {
        file.validate().map_err(|e| format!("{}: {e}", file.name))?;
    }
    Ok(files)
}
