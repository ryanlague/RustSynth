use super::{characters::Profile, file_system};
use crate::config::MAX_BAND_MEMBERS;

pub const DIRECTORY: &str = "data/bands";

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Lineup {
    pub name: String,
    pub members: Vec<Profile>,
}

pub fn names() -> Result<Vec<String>, String> {
    Ok(super::sorted_names(
        load(DIRECTORY)?.into_iter().map(|band| band.name),
    ))
}

pub fn load(dir: &str) -> Result<Vec<Lineup>, String> {
    let files: Vec<Lineup> = file_system::read(dir)?;
    for lineup in &files {
        lineup.validate()?;
    }
    Ok(files)
}

impl Lineup {
    fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_BAND_MEMBERS).contains(&self.members.len()) {
            return Err(format!("{} needs 1–{MAX_BAND_MEMBERS} players", self.name));
        }
        for member in &self.members {
            member.validate()?;
        }
        Ok(())
    }
}

pub fn save(dir: &str, lineup: &Lineup) -> Result<(), String> {
    lineup.validate()?;
    file_system::save(dir, &lineup.name, lineup)
}

pub fn find(dir: &str, name: &str) -> Result<Option<Lineup>, String> {
    Ok(load(dir)?.into_iter().find(|lineup| lineup.name == name))
}

pub fn get(name: &str) -> Result<Lineup, String> {
    find(DIRECTORY, name)?.ok_or_else(|| format!("Unknown band {name:?}"))
}

#[test]
fn lineup_accepts_one_through_the_band_limit() {
    let member = super::characters::catalog()[0].clone();
    let mut band = Lineup {
        name: "Test".into(),
        members: Vec::new(),
    };
    assert!(band.validate().is_err());
    band.members.push(member.clone());
    band.validate().unwrap();
    band.members.resize(MAX_BAND_MEMBERS, member.clone());
    band.validate().unwrap();
    band.members.push(member);
    assert!(band.validate().is_err());
}
