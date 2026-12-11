// Control messages have fixed lengths. Track IDs and song JSON have length prefixes.
pub(crate) mod song_change;
pub(crate) mod transport;

use crate::character::{Character, CharacterName};
use rust_synth_engine::{config, song::Song};
use std::{
    error::Error,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

// The greeting uses one hexadecimal digit for the handshake version.
pub(crate) const HELLO: &[u8; 6] = b"HELOA\n";

fn send_hello(writer: &mut impl Write, character: Character) -> io::Result<()> {
    writer.write_all(HELLO)?;
    writer.write_all(&[character.wire_id()])
}

pub(crate) fn receive_hello(reader: &mut impl Read) -> io::Result<Character> {
    let mut id = [0];
    reader.read_exact(&mut id)?;
    Character::from_wire(id[0])
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid character ID"))
}

pub(crate) fn handshake(
    stream: &mut TcpStream,
    character: Character,
) -> io::Result<(u8, CharacterName)> {
    stream.set_nodelay(true)?;

    send_hello(stream, character)?;
    expect(stream, b"WELCOME\n")?;

    let mut welcome = [0; 2];
    stream.read_exact(&mut welcome)?;
    let [id, number] = welcome;
    if id == 0 || number == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid player identity",
        ));
    }
    Ok((id, CharacterName { character, number }))
}

pub(crate) enum Command {
    ReplaceSong,
    AssignTracks(Vec<u8>),
    ReadClock,
    Schedule { time_us: u64, beat: f64 },
    Hold { time_us: u64 },
    ConfirmAssignment,
    EndSession,
}

impl Command {
    pub(crate) fn read(reader: &mut impl Read) -> Result<Self, Box<dyn std::error::Error>> {
        let mut tag = [0];
        reader.read_exact(&mut tag)?;
        Ok(match tag[0] {
            b'N' => Self::ReplaceSong,
            b'A' => Self::AssignTracks(receive_tracks(reader)?),
            b'S' => Self::ReadClock,
            b'P' => Self::Schedule {
                time_us: read_time(reader)?,
                beat: f64::from_bits(read_time(reader)?),
            },
            b'H' => Self::Hold {
                time_us: read_time(reader)?,
            },
            b'C' => Self::ConfirmAssignment,
            b'E' => Self::EndSession,
            _ => return Err("Unknown conductor command".into()),
        })
    }

    pub(crate) fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        match self {
            Self::ReplaceSong => writer.write_all(b"N"),
            Self::AssignTracks(tracks) => {
                writer.write_all(b"A")?;
                send_tracks(writer, tracks)
            }
            Self::ReadClock => writer.write_all(b"S"),
            Self::Schedule { time_us, beat } => {
                writer.write_all(b"P")?;
                writer.write_all(&time_us.to_be_bytes())?;
                writer.write_all(&beat.to_be_bytes())
            }
            Self::Hold { time_us } => {
                writer.write_all(b"H")?;
                writer.write_all(&time_us.to_be_bytes())
            }
            Self::ConfirmAssignment => writer.write_all(b"C"),
            Self::EndSession => writer.write_all(b"E"),
        }
    }
}

pub(crate) fn expect(reader: &mut impl Read, expected: &[u8]) -> io::Result<()> {
    let mut received = vec![0; expected.len()];
    reader.read_exact(&mut received)?;
    if received != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Expected {}", String::from_utf8_lossy(expected).trim()),
        ));
    }
    Ok(())
}

fn send_tracks(writer: &mut impl Write, ids: &[u8]) -> io::Result<()> {
    writer.write_all(&(ids.len() as u16).to_be_bytes())?;
    writer.write_all(ids)
}

pub(crate) fn send_song(writer: &mut impl Write, song: &[u8]) -> io::Result<()> {
    writer.write_all(&(song.len() as u32).to_be_bytes())?;
    writer.write_all(song)
}

fn receive_tracks(reader: &mut impl Read) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut count = [0; 2];
    reader.read_exact(&mut count)?;
    let count = usize::from(u16::from_be_bytes(count));
    if count > usize::from(u8::MAX) {
        return Err("Too many assigned tracks".into());
    }
    let mut ids = vec![0; count];
    reader.read_exact(&mut ids)?;
    Ok(ids)
}

pub(crate) fn receive_song(reader: &mut impl Read) -> Result<Song, Box<dyn std::error::Error>> {
    let mut size = [0; 4];
    reader.read_exact(&mut size)?;
    let size = u32::from_be_bytes(size);
    if u64::from(size) > config::MAX_PROJECT_FILE_BYTES {
        return Err("Song exceeds the size limit".into());
    }
    let mut bytes = vec![0; size as usize];
    reader.read_exact(&mut bytes)?;
    let song: Song = serde_json::from_slice(&bytes)?;
    song.validate()?;
    Ok(song)
}

pub(crate) fn read_time(reader: &mut impl Read) -> io::Result<u64> {
    let mut bytes = [0; 8];
    reader.read_exact(&mut bytes)?;
    Ok(u64::from_be_bytes(bytes))
}

fn send_request(
    address: SocketAddr,
    greeting: &[u8],
    fields: &[&[u8]],
) -> Result<(), Box<dyn Error>> {
    let timeout = Duration::from_secs(15);
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(greeting)?;
    for field in fields {
        stream.write_all(field)?;
    }
    let mut length = [0; 2];
    stream.read_exact(&mut length)?;
    let length = u16::from_be_bytes(length);
    if length != 0 {
        let mut message = vec![0; usize::from(length)];
        stream.read_exact(&mut message)?;
        return Err(String::from_utf8(message)?.into());
    }
    Ok(())
}

pub(super) fn reply(writer: &mut impl Write, result: Result<(), Box<dyn Error>>) -> io::Result<()> {
    let message = result.err().map(|e| e.to_string()).unwrap_or_default();
    let length = u16::try_from(message.len()).map_err(io::Error::other)?;
    writer.write_all(&length.to_be_bytes())?;
    writer.write_all(message.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduled_hold_round_trips_and_leaves_the_next_command_intact() {
        let mut bytes = Vec::new();
        Command::Hold { time_us: 123_456 }
            .write(&mut bytes)
            .unwrap();
        Command::ConfirmAssignment.write(&mut bytes).unwrap();
        let mut reader = bytes.as_slice();
        assert!(matches!(
            Command::read(&mut reader).unwrap(),
            Command::Hold { time_us: 123_456 }
        ));
        assert!(matches!(
            Command::read(&mut reader).unwrap(),
            Command::ConfirmAssignment
        ));
        assert!(reader.is_empty());
    }

    #[test]
    fn handshake_rejects_missing_and_unknown_character_ids() {
        let mut bytes = Vec::new();
        let character = "Wren".parse().unwrap();
        send_hello(&mut bytes, character).unwrap();
        for id in [0, u8::MAX] {
            bytes[HELLO.len()] = id;
            let error = receive_hello(&mut &bytes[HELLO.len()..]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(error.to_string(), "Invalid character ID");
        }
    }

    #[test]
    fn hello_contains_only_the_greeting_and_character_id() {
        let character: Character = "Wren".parse().unwrap();
        let mut bytes = Vec::new();
        send_hello(&mut bytes, character).unwrap();
        assert_eq!(&bytes[..HELLO.len()], HELLO);
        assert_eq!(&bytes[HELLO.len()..], &[character.wire_id()]);
        let mut reader = &bytes[HELLO.len()..];
        assert_eq!(receive_hello(&mut reader).unwrap(), character);
        assert!(reader.is_empty());
    }
}
