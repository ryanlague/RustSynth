use super::{characters::Profile, file_system};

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
        if !(1..=8).contains(&self.members.len()) {
            return Err(format!("{} needs 1–8 players", self.name));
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
