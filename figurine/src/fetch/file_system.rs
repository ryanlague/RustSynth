use rust_synth_engine::song::Song;
use std::path::Path;

pub(crate) fn validate_song_id(song_id: &str) -> Result<(), String> {
    let path = Path::new(song_id);
    if song_id.len() > usize::from(u8::MAX)
        || path.file_name() != Some(path.as_os_str())
        || path.extension().is_some()
        || song_id.chars().any(char::is_control)
        || song_id.contains('\\')
    {
        return Err(format!(
            "Invalid song ID {song_id:?}. Use a name without a path or extension, such as hey_jude"
        ));
    }
    Ok(())
}

pub(crate) fn get_song(song_id: &str) -> Result<Song, String> {
    validate_song_id(song_id)?;
    Song::read(&Song::default_path(song_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bare_song_ids_are_accepted() {
        assert!(validate_song_id("hey_jude").is_ok());
        for name in [
            "",
            ".",
            "..",
            "../hey_jude",
            "/tmp/song",
            "sub\\song",
            "two\nlines",
            "song.json",
            &"x".repeat(256),
        ] {
            assert!(validate_song_id(name).is_err(), "{name:?}");
        }
    }
}
