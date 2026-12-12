use protocol::song_change::validate_song_id;
use rust_synth_engine::{
    config::{PROJECT_DIRECTORY, PROJECT_FILE_SUFFIX},
    song::Song,
};

pub(crate) fn get_song(song_id: &str) -> Result<Song, String> {
    validate_song_id(song_id)?;
    Song::read(&Song::default_path(song_id))
}

pub(crate) fn adjacent_song(current: &str, forward: bool) -> Result<String, String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(PROJECT_DIRECTORY).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().map_err(|e| e.to_string())?.is_file()
            && let Some(file) = entry.file_name().to_str()
            && let Some(name) = file.strip_suffix(PROJECT_FILE_SUFFIX)
            && validate_song_id(name).is_ok()
        {
            names.push(name.to_owned());
        }
    }
    neighbor(names, current, forward)
}

fn neighbor(mut names: Vec<String>, current: &str, forward: bool) -> Result<String, String> {
    names.sort_unstable();
    let index = names
        .iter()
        .position(|name| name == current)
        .ok_or_else(|| format!("Song {current} is missing from {PROJECT_DIRECTORY}"))?;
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
    fn songs_are_alphabetical_and_wrap_in_both_directions() {
        let names = vec!["c".into(), "a".into(), "b".into()];
        assert_eq!(neighbor(names.clone(), "a", true).unwrap(), "b");
        assert_eq!(neighbor(names.clone(), "a", false).unwrap(), "c");
        assert_eq!(neighbor(names, "c", true).unwrap(), "a");
        assert!(neighbor(vec![], "a", true).is_err());
    }
}
