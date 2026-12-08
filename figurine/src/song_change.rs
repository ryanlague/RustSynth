//! One-shot song requests share the session listener without joining as a player.
use rust_synth_engine::song::Song;
use std::{
    error::Error,
    io::{self, Read},
    net::SocketAddr,
    path::Path,
};

pub(super) const GREETING: &[u8; 6] = b"SONG1\n";

pub(super) fn named_song_path(name: &str) -> io::Result<String> {
    if name.is_empty()
        || name.len() > 255
        || Path::new(name).file_name() != Some(name.as_ref())
        || name.chars().any(char::is_control)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a song name such as hey_jude",
        ));
    }
    Ok(Song::default_path(name))
}

pub(super) fn request(address: SocketAddr, name: &str) -> Result<(), Box<dyn Error>> {
    named_song_path(name)?;
    crate::protocol::send_request(address, GREETING, &[&[name.len() as u8], name.as_bytes()])?;
    println!("Conductor accepted song {name}.");
    Ok(())
}

pub(super) fn read_name(reader: &mut impl Read) -> io::Result<String> {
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
    fn requests_select_only_named_songs_in_the_conductors_directory() {
        assert_eq!(
            named_song_path("hey_jude").unwrap(),
            Song::default_path("hey_jude")
        );
        for name in ["", ".", "..", "../hey_jude", "/tmp/song", "two\nlines"] {
            assert!(named_song_path(name).is_err());
        }
    }
}
