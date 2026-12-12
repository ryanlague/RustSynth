//! One-shot song requests share the session listener without joining as a player.
use std::path::Path;

use std::{
    error::Error,
    io::{self, Read},
};

pub const GREETING: &[u8; 6] = b"SONG1\n";

pub fn validate_song_id(song_id: &str) -> Result<(), String> {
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

pub fn request(stream: &mut impl super::Connection, name: &str) -> Result<(), Box<dyn Error>> {
    validate_song_id(name)?;
    super::send_request(stream, GREETING, &[&[name.len() as u8], name.as_bytes()])
}

pub fn read_name(reader: &mut impl Read) -> io::Result<String> {
    let mut length = [0];
    reader.read_exact(&mut length)?;
    let mut name = vec![0; usize::from(length[0])];
    reader.read_exact(&mut name)?;
    String::from_utf8(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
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
