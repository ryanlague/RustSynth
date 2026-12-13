//! Studio saves character definitions separately from songs. Every machine in
//! a network session needs the same file because the handshake only sends IDs.
use crate::character::Character;
use rust_synth_engine::{
    instrument_set::InstrumentSet, instrument_type::Family, song::write_json_file,
};
use std::sync::OnceLock;

pub const PATH: &str = "data/characters.json";
static CUSTOM: OnceLock<Vec<Profile>> = OnceLock::new();

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Profile {
    pub id: u8,
    pub name: String,
    pub family: Family,
    pub instruments: InstrumentSet,
}
impl From<Character> for Profile {
    fn from(c: Character) -> Self {
        Self {
            id: c.wire_id(),
            name: c.to_string(),
            family: c.preferred_family(),
            instruments: c.instruments(),
        }
    }
}
pub fn builtins() -> Vec<Profile> {
    (1..128)
        .map_while(Character::from_wire)
        .map(Profile::from)
        .collect()
}
fn validate(custom: &[Profile]) -> Result<(), String> {
    let mut used = builtins();
    for p in custom {
        if p.id < 128 || used.iter().any(|other| other.id == p.id) {
            return Err(format!(
                "Use a unique character ID from 128 to 255 for {}",
                p.name
            ));
        }
        if p.name.is_empty()
            || p.name.len() > 32
            || p.name.trim() != p.name
            || p.name.chars().any(char::is_control)
            || used
                .iter()
                .any(|other| other.name.eq_ignore_ascii_case(&p.name))
        {
            return Err("Choose a unique character name of 1–32 bytes".into());
        }
        for voice in [
            p.instruments.lead,
            p.instruments.chordal,
            p.instruments.bass,
        ] {
            if let Some(patch) = voice.patch {
                patch.validate()?;
            }
        }
        used.push(p.clone());
    }
    Ok(())
}
pub fn load(path: &str) -> Result<Vec<Profile>, String> {
    let data = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        other => other.map_err(|e| e.to_string())?,
    };
    let profiles: Vec<Profile> = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    validate(&profiles)?;
    Ok(profiles)
}
pub fn save(path: &str, custom: &[Profile]) -> Result<(), String> {
    validate(custom)?;
    write_json_file(
        path,
        &serde_json::to_vec_pretty(custom).map_err(|e| e.to_string())?,
    )
}
pub fn install() -> Result<(), String> {
    CUSTOM
        .set(load(PATH).map_err(|e| format!("{PATH}: {e}"))?)
        .map_err(|_| "Characters already installed".into())
}
pub(crate) fn find(id: u8) -> Option<&'static Profile> {
    CUSTOM.get()?.iter().find(|p| p.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_synth_engine::{
        instrument_type::TrackRole, presets::InstrumentKind, synth::ToneFilter,
    };
    #[test]
    fn custom_character_round_trip_preserves_roles_and_embedded_sound() {
        let mut p = builtins().remove(0);
        let file = std::env::temp_dir().join(format!("band-character-{}.json", std::process::id()));
        let path = file.to_str().unwrap();
        p.id = 128;
        assert!(save(path, &[p.clone()]).is_err());
        p.name = "Mockingbird".into();
        let mut settings = InstrumentKind::Piano.preset().settings;
        settings.filter = ToneFilter::LowPass(1500.);
        p.instruments.lead.patch = Some(settings);
        assert!(save(path, &[p.clone(), p.clone()]).is_err());
        save(path, std::slice::from_ref(&p)).unwrap();
        let profiles = load(path).unwrap();
        assert_eq!(profiles[0], p);
        assert_eq!(
            profiles[0]
                .instruments
                .sound(InstrumentKind::LeadVoice, TrackRole::Lead),
            settings
        );
        std::fs::remove_file(path).unwrap();
    }
}
