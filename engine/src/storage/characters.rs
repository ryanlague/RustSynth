//! Files own their wire IDs. Directory order never changes a character's identity.
use super::file_system;
use crate::{
    config::MAX_CHARACTER_NAME_BYTES,
    instrument_set::{self, InstrumentSet},
    instrument_type::Family,
};
use std::sync::{Arc, OnceLock, RwLock};

pub const DIRECTORY: &str = "data/characters";

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Profile {
    pub id: u8,
    pub name: String,
    pub family: Family,
    /// Ordered repertoire. The first song is selected when taking the lead.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub songs: Vec<String>,
    pub instruments: InstrumentSet,
}

impl Profile {
    pub fn validate(&self) -> Result<(), String> {
        if self.id == 0 || self.name.len() > MAX_CHARACTER_NAME_BYTES {
            return Err(format!(
                "Use a nonzero character ID and a name of 1–{MAX_CHARACTER_NAME_BYTES} bytes"
            ));
        }
        file_system::filename(&self.name)?;
        for voice in [
            self.instruments.lead,
            self.instruments.chordal,
            self.instruments.bass,
        ] {
            voice.validate()?;
        }
        Ok(())
    }
}

pub fn load(dir: &str) -> Result<Vec<Profile>, String> {
    let mut profiles: Vec<Profile> = file_system::read(dir)?;
    profiles.sort_by_key(|p| p.id);
    for (i, p) in profiles.iter().enumerate() {
        p.validate()?;
        if profiles[..i]
            .iter()
            .any(|old| old.id == p.id || old.name.eq_ignore_ascii_case(&p.name))
        {
            return Err(format!(
                "Duplicate character ID or name for {} ({})",
                p.name, p.id
            ));
        }
    }
    Ok(profiles)
}

pub fn save(dir: &str, profile: &Profile) -> Result<(), String> {
    save_checked(dir, profile, &load(dir)?)
}

/// Keep an existing character's wire ID, or assign the first unused one for a copy.
pub fn save_as(dir: &str, name: &str, draft: &Profile) -> Result<Profile, String> {
    let existing = load(dir)?;
    let mut profile = draft.clone();
    profile.name = name.trim().into();
    // Copy the sound settings but preserve the destination's repertoire.
    if let Some(saved) = existing.iter().find(|p| p.name == profile.name) {
        profile.id = saved.id;
        profile.songs.clone_from(&saved.songs);
    } else {
        profile.id = (1..=u8::MAX)
            .find(|id| !existing.iter().any(|p| p.id == *id))
            .ok_or("Character library is full")?;
        profile.songs.clear();
    }
    save_checked(dir, &profile, &existing)?;
    Ok(profile)
}

fn save_checked(dir: &str, profile: &Profile, existing: &[Profile]) -> Result<(), String> {
    profile.validate()?;
    if existing
        .iter()
        .any(|p| (p.id == profile.id) != (p.name == profile.name))
    {
        return Err("Existing character IDs and names must stay paired".into());
    }
    file_system::save(dir, &profile.name, profile)
}

type Profiles = Arc<Vec<Profile>>;
static CATALOG: OnceLock<Result<RwLock<Profiles>, String>> = OnceLock::new();
fn store() -> Result<&'static RwLock<Profiles>, String> {
    CATALOG
        .get_or_init(|| {
            instrument_set::initialize()?;
            let files = load(DIRECTORY)?;
            if files.is_empty() {
                return Err(format!("No character files in {DIRECTORY}"));
            }
            Ok(RwLock::new(Arc::new(files)))
        })
        .as_ref()
        .map_err(Clone::clone)
}
fn library() -> Result<Profiles, String> {
    Ok(store()?.read().unwrap().clone())
}
pub(super) fn replace(files: Vec<Profile>) {
    *store().unwrap().write().unwrap() = Arc::new(files);
}

/// Only ownership sessions require exclusive, installed song IDs.
pub fn validate_ownership() -> Result<(), String> {
    check_owners(&library()?, &super::songs::names()?)
}

pub(super) fn check_owners(profiles: &[Profile], available: &[String]) -> Result<(), String> {
    let mut owners = std::collections::HashMap::new();
    for profile in profiles {
        for song in &profile.songs {
            if !available.contains(song) {
                return Err(format!("{} owns missing song {song:?}", profile.name));
            }
            if let Some(other) = owners.insert(song, &profile.name) {
                return Err(format!(
                    "Duplicate ownership of {song:?} by {other} and {}",
                    profile.name
                ));
            }
        }
    }
    Ok(())
}

pub fn install() -> Result<(), String> {
    library().map(|_| ())
}

/// List active characters without changing the catalog’s wire ID order.
pub fn names() -> Result<Vec<String>, String> {
    Ok(super::sorted_names(
        library()?.iter().map(|profile| profile.name.clone()),
    ))
}

pub fn catalog() -> Profiles {
    library().expect("Invalid character library")
}

/// Borrow from one catalog snapshot, copying only what the caller needs.
pub(crate) fn lookup<T>(id: u8, read: impl FnOnce(&Profile) -> T) -> Option<T> {
    catalog().iter().find(|p| p.id == id).map(read)
}

pub fn find(id: u8) -> Option<Profile> {
    lookup(id, Profile::clone)
}

pub fn get(name: &str) -> Result<Profile, String> {
    load(DIRECTORY)?
        .into_iter()
        .find(|p| p.name == name)
        .ok_or_else(|| format!("Unknown character {name:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ownership_rejects_missing_and_duplicate_songs_but_allows_empty_lists() {
        let mut profiles = catalog()[..2].to_vec();
        let available = vec!["first".to_owned()];
        profiles[0].songs = available.clone();
        profiles[1].songs.clear();
        check_owners(&profiles, &available).unwrap();
        assert!(check_owners(&profiles, &[]).is_err());
        profiles[1].songs = available.clone();
        assert!(check_owners(&profiles, &available).is_err());
    }

    #[test]
    fn save_as_preserves_ids_and_reuses_the_first_gap() {
        let dir = std::env::temp_dir().join(format!(
            "{}-save-as-{}",
            crate::config::APP_NAME.slug,
            std::process::id()
        ));
        let path = dir.to_str().unwrap();
        let mut draft = catalog()[0].clone();
        draft.id = 2;
        draft.name = "Pipit".into();
        save(path, &draft).unwrap();
        let copy = save_as(path, "Swift", &draft).unwrap();
        assert_eq!(copy.id, 1);
        assert!(copy.songs.is_empty());
        assert_eq!(save_as(path, "Pipit", &copy).unwrap().id, 2);
        assert_eq!(load(path).unwrap(), vec![copy, draft]);
        for file in ["swift.json", "pipit.json", "pipit.json.bak"] {
            std::fs::remove_file(dir.join(file)).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn character_files_preserve_custom_sounds_and_reject_collisions() {
        let dir = std::env::temp_dir().join(format!(
            "{}-profiles-{}",
            crate::config::APP_NAME.slug,
            std::process::id()
        ));
        let path = dir.to_str().unwrap();
        let mut p = catalog()[0].clone();
        p.id = 128;
        p.name = "Mockingbird".into();
        p.instruments.lead.patch = Some(crate::presets::InstrumentKind::Piano.preset().settings);
        save(path, &p).unwrap();
        assert_eq!(load(path).unwrap(), vec![p.clone()]);
        p.name = "Other".into();
        assert!(save(path, &p).is_err());
        std::fs::remove_file(dir.join("mockingbird.json")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
