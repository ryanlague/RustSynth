use super::file_system;
pub use crate::config::PROJECT_DIRECTORY as DIRECTORY;
use crate::{config, song::Song};

pub fn get(id: &str) -> Result<Song, String> {
    read(&file_system::named_path(
        DIRECTORY,
        id,
        config::PROJECT_FILE_SUFFIX,
    )?)
}

/// Studio can open files whose names are not valid session IDs.
pub fn file_names() -> Result<Vec<String>, String> {
    file_system::names(DIRECTORY, config::PROJECT_FILE_SUFFIX)
}

pub fn names() -> Result<Vec<String>, String> {
    let mut ids = file_names()?;
    ids.retain(|id| file_system::validate_id(id).is_ok());
    Ok(ids)
}

pub fn adjacent(current: &str, forward: bool) -> Result<String, String> {
    neighbor(names()?, current, forward)
}

pub fn default_path(name: &str) -> String {
    format!("{}/{name}{}", DIRECTORY, config::PROJECT_FILE_SUFFIX)
}

pub fn read(path: &str) -> Result<Song, String> {
    let mut reader = file_system::open(path, "Song")?;
    let project: Song = match serde_json::from_reader(&mut reader) {
        Ok(project) => project,
        Err(error) => {
            use std::io::Seek;
            reader.rewind().map_err(|e| e.to_string())?;
            let legacy: serde_json::Value =
                serde_json::from_reader(reader).map_err(|e| e.to_string())?;
            if legacy["version"] != 1 {
                return Err(error.to_string());
            }
            Song::from_version_one(legacy)?
        }
    };
    project.validate()?;
    Ok(project)
}

pub fn write(path: &str, song: &Song) -> Result<(), String> {
    song.validate()?;
    file_system::write(path, song)
}

fn neighbor(mut names: Vec<String>, current: &str, forward: bool) -> Result<String, String> {
    let index = names
        .iter()
        .position(|name| name == current)
        .ok_or_else(|| format!("Song {current} is missing from {DIRECTORY}"))?;
    let count = names.len();
    let next = if forward {
        index + 1
    } else {
        index + count - 1
    };
    Ok(names.swap_remove(next % count))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorted_songs_wrap_in_both_directions() {
        let names = vec!["a".into(), "b".into(), "c".into()];
        assert_eq!(neighbor(names.clone(), "a", true).unwrap(), "b");
        assert_eq!(neighbor(names.clone(), "a", false).unwrap(), "c");
        assert_eq!(neighbor(names, "c", true).unwrap(), "a");
        assert!(neighbor(vec![], "a", true).is_err());
    }
}
