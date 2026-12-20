//! One-shot song requests share the session listener without joining as a player.

use crate::Schedule;
use std::{
    error::Error,
    io::{self, Read},
};

pub const SCHEDULED_GREETING: &[u8; 6] = b"SONG2\n";
pub const GREETING: &[u8; 6] = b"SONG1\n";

/// Storage validates the ID before opening a file. The wire length is one byte.
pub fn request(stream: &mut impl super::Connection, name: &str) -> Result<(), Box<dyn Error>> {
    request_at(stream, name, Schedule::DEFAULT_SONG_CHANGE)
}

pub fn request_at(
    stream: &mut impl super::Connection,
    name: &str,
    schedule: Schedule,
) -> Result<(), Box<dyn Error>> {
    let length = u8::try_from(name.len()).map_err(|_| "Song ID exceeds 255 bytes")?;
    if schedule == Schedule::DEFAULT_SONG_CHANGE {
        super::send_request(stream, GREETING, &[&[length], name.as_bytes()])
    } else {
        super::send_request(
            stream,
            SCHEDULED_GREETING,
            &[&[schedule as u8, length], name.as_bytes()],
        )
    }
}

pub fn read_request(reader: &mut impl Read, greeting: &[u8; 6]) -> io::Result<(String, Schedule)> {
    let schedule = match greeting {
        GREETING => Schedule::DEFAULT_SONG_CHANGE,
        SCHEDULED_GREETING => Schedule::read(reader)?,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unknown song greeting",
            ));
        }
    };
    Ok((read_name(reader)?, schedule))
}

fn read_name(reader: &mut impl Read) -> io::Result<String> {
    let mut length = [0];
    reader.read_exact(&mut length)?;
    let mut buffer = [0; u8::MAX as usize];
    let name = &mut buffer[..usize::from(length[0])];
    reader.read_exact(name)?;
    std::str::from_utf8(name)
        .map(str::to_owned)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversized_song_ids_are_rejected_before_writing() {
        let mut stream = io::Cursor::new(Vec::new());
        assert!(request(&mut stream, &"é".repeat(128)).is_err());
        assert!(stream.into_inner().is_empty());
    }
}
