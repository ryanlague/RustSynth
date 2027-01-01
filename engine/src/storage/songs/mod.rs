mod format;
use super::file_system;
pub use crate::config::PROJECT_DIRECTORY as DIRECTORY;
use crate::{config, song::Song};
use format::SongFile;

pub fn get(id: &str) -> Result<Song, String> {
    read(&file_system::named_path(DIRECTORY, id)?)
}

/// All local entries available in the Studio file picker.
pub fn file_names() -> Result<Vec<String>, String> {
    file_system::file_names(DIRECTORY)
}

/// Entries addressable by a session ID.
pub fn names() -> Result<Vec<String>, String> {
    file_system::names(DIRECTORY)
}

pub fn default_path(name: &str) -> String {
    file_system::default_path(DIRECTORY, name)
}

pub fn read(path: &str) -> Result<Song, String> {
    let mut reader = file_system::open(path, "Song")?;
    let project = match serde_json::from_reader::<_, SongFile>(&mut reader) {
        Ok(file) if matches!(file.version, 3 | config::SONG_FILE_VERSION) => file.into_song()?,
        Ok(file) => read_legacy(reader, format!("Unsupported song version {}", file.version))?,
        Err(error) => read_legacy(reader, error.to_string())?,
    };
    project.validate()?;
    for stem in project
        .tracks
        .iter()
        .filter_map(|track| track.audio.as_ref())
    {
        stem.check()?;
    }
    Ok(project)
}

// Keep the normal load path streaming. Only older files need a second pass.
fn read_legacy(
    mut reader: impl std::io::Read + std::io::Seek,
    error: String,
) -> Result<Song, String> {
    reader.rewind().map_err(|e| e.to_string())?;
    let legacy: serde_json::Value = serde_json::from_reader(reader).map_err(|e| e.to_string())?;
    match legacy["version"].as_u64() {
        Some(1) => Song::from_version_one(legacy),
        Some(2) => serde_json::from_value(legacy).map_err(|e| e.to_string()),
        Some(v) if v != u64::from(config::SONG_FILE_VERSION) => {
            Err(format!("Unsupported song version {v}"))
        }
        _ => Err(error),
    }
}

pub fn write(path: &str, song: &Song) -> Result<(), String> {
    file_system::write(path, &SongFile::from_song(song)?)
}

pub fn adjacent(mut names: Vec<String>, current: &str, forward: bool) -> Result<String, String> {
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
    fn recordings_survive_studio_save_and_load() {
        let original = get("twinkle").unwrap();
        let encoded = serde_json::to_vec(&SongFile::from_song(&original).unwrap()).unwrap();
        let restored = serde_json::from_slice::<SongFile>(&encoded)
            .unwrap()
            .into_song()
            .unwrap();
        assert_eq!(original.tracks[0].audio, restored.tracks[0].audio);
    }

    #[test]
    fn sorted_songs_wrap_in_both_directions() {
        let names = vec!["a".into(), "b".into(), "c".into()];
        assert_eq!(adjacent(names.clone(), "a", true).unwrap(), "b");
        assert_eq!(adjacent(names.clone(), "a", false).unwrap(), "c");
        assert_eq!(adjacent(names, "c", true).unwrap(), "a");
        assert!(adjacent(vec![], "a", true).is_err());
    }

    #[test]
    fn missing_meter_defaults_to_common_time_and_invalid_meters_fail() {
        let mut song = get("fur_elise").unwrap();
        assert_eq!(song.time_signature.denominator, 8);
        let mut value = serde_json::to_value(SongFile::from_song(&song).unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("time_signature");
        let legacy: SongFile = serde_json::from_value(value).unwrap();
        assert_eq!(
            legacy.into_song().unwrap().time_signature,
            Default::default()
        );
        song.time_signature.denominator = 0;
        assert!(song.validate().is_err());
        song.time_signature.denominator = 4;
        song.time_signature.pickup = song.time_signature.numerator;
        assert!(song.validate().is_err());
    }

    #[test]
    fn files_embed_track_metadata_and_keep_drum_mappings() {
        for id in names().unwrap() {
            let song = get(&id).unwrap();
            let json = serde_json::to_value(SongFile::from_song(&song).unwrap()).unwrap();
            assert!(json.get("instruments").is_none());
            for (row, track) in json["tracks"].as_array().unwrap().iter().zip(&song.tracks) {
                let instrument = song.instrument(track.instrument_id).unwrap();
                assert_eq!(row["name"], instrument.name);
                assert_eq!(row["kind"], serde_json::to_value(instrument.kind).unwrap());
                assert!(row.get("instrument_id").is_none());
            }
            let file: SongFile = serde_json::from_value(json).unwrap();
            assert!(file.into_song().unwrap() == song, "{id}");
        }
    }

    #[test]
    fn legacy_mixer_slots_survive_sharing_and_empty_tracks() {
        let mut song = get("fur_elise").unwrap();
        song.tracks[1].instrument_id = song.tracks[0].instrument_id;
        let path = std::env::temp_dir().join(format!("legacy-song-{}.json", std::process::id()));
        for _ in 0..2 {
            std::fs::write(&path, song.to_bytes().unwrap()).unwrap();
            let original = read(path.to_str().unwrap()).unwrap();
            assert!(original == song);
            let file = SongFile::from_song(&original).unwrap();
            let json = serde_json::to_vec(&file).unwrap();
            std::fs::write(&path, json).unwrap();
            assert!(read(path.to_str().unwrap()).unwrap() == song);
            song.tracks.clear();
        }
        std::fs::remove_file(path).unwrap();
    }
}
