//! Replace a stopped figurine's catalogs in dependency order. The current
//! renderer owns prepared voices, so no catalog locks enter its audio callback.
use super::{characters, drum_kits, file_system, songs};
use crate::{instrument_set, presets};
use std::path::PathBuf;

pub fn initial_root(root: PathBuf) {
    file_system::set_root(Some(root));
}

/// The caller serializes changes at a stopped transport boundary.
pub fn reload(root: PathBuf, required_song: Option<&str>) -> Result<(), String> {
    characters::install()?;
    let existing = songs::names()?;
    let previous = file_system::set_root(Some(root));
    let mut old_sounds = None;
    let mut old_kits = None;
    let result = (|| {
        let sounds = presets::load_sounds()?;
        let kits = drum_kits::load(drum_kits::DIRECTORY)?;
        if !kits.iter().any(|k| k.name == "acoustic") {
            return Err("Missing acoustic kit".into());
        }
        old_sounds = Some(presets::swap(sounds));
        old_kits = Some(instrument_set::swap_kits(kits));
        let profiles = characters::load(characters::DIRECTORY)?;
        for old in characters::catalog().iter() {
            let next = profiles
                .iter()
                .find(|p| p.id == old.id && p.name == old.name)
                .ok_or_else(|| format!("Character {} changed identity", old.name))?;
            if old.songs.iter().any(|id| !next.songs.contains(id)) {
                return Err(format!("{} would lose a song", old.name));
            }
        }
        let available = songs::names()?;
        if existing.iter().any(|song| !available.contains(song)) {
            return Err("An installed song would disappear".into());
        }
        characters::check_owners(&profiles, &available)?;
        if let Some(song) = required_song {
            songs::get(song)?;
        }
        characters::replace(profiles);
        Ok(())
    })();
    if result.is_err() {
        if let Some(old) = old_sounds {
            presets::swap(old);
        }
        if let Some(old) = old_kits {
            instrument_set::swap_kits(old);
        }
        file_system::set_root(previous);
    }
    result
}
