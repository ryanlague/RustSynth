// Control messages have fixed lengths. Track IDs and song JSON have length prefixes.
pub mod catalog;
mod request;
pub use request::Request;
mod schedule;
pub use schedule::Schedule;
pub mod session;
pub mod song_change;
pub mod transport;
pub mod volume;
use volume::Level;

use std::{
    error::Error,
    io::{self, Read, Write},
};

/// A reliable, ordered, bidirectional stream. Writes must reach the peer
/// without an explicit flush, since the other side may be waiting to reply.
pub trait Connection: Read + Write + Send {}
impl<T: Read + Write + Send> Connection for T {}

/// The conductor reserves the first player ID for its local connection.
pub const LOCAL_PLAYER_ID: u8 = 1;

// Keep the six-byte greeting as the hexadecimal version grows to two digits.
pub const PLAYBACK_VERSION: u16 = 0x10;
// Extended players accept read-only version queries and stopped-session reloads.
pub const DEVICE_HELLO: &[u8; 6] = b"DEV10\n";
pub const HELLO: &[u8; 6] = b"HEL10\n";

fn send_hello(
    writer: &mut impl Write,
    character: u8,
    schedule: Schedule,
    level: Level,
) -> io::Result<()> {
    writer.write_all(HELLO)?;
    writer.write_all(&[character, schedule as u8, level.percent()])
}

pub fn receive_hello(reader: &mut impl Read) -> io::Result<(u8, Schedule, Level)> {
    let mut id = [0];
    reader.read_exact(&mut id)?;
    Ok((id[0], Schedule::read(reader)?, Level::read(reader)?))
}

pub const CLOCK_BYTES: usize = 1 + size_of::<u64>();

pub fn send_clock(writer: &mut impl Write, time_us: u64, leaving: bool) -> io::Result<()> {
    let mut reply = [0; CLOCK_BYTES];
    reply[0] = u8::from(leaving);
    reply[1..].copy_from_slice(&time_us.to_be_bytes());
    writer.write_all(&reply)
}

pub fn read_clock(reader: &mut impl Read) -> io::Result<(u64, bool)> {
    let leaving = read_flag(reader, "Invalid leave flag")?;
    Ok((read_time(reader)?, leaving))
}

const WELCOME: &[u8; 8] = b"WELCOME\n";

pub fn send_welcome(writer: &mut impl Write, id: u8, number: u8) -> io::Result<()> {
    writer.write_all(WELCOME)?;
    writer.write_all(&[id, number])
}

fn receive_welcome(reader: &mut impl Read) -> io::Result<(u8, u8)> {
    expect(reader, WELCOME)?;
    let mut identity = [0; 2];
    reader.read_exact(&mut identity)?;
    let [id, number] = identity;
    if id == 0 || number == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid player identity",
        ));
    }
    Ok((id, number))
}

pub fn handshake(
    stream: &mut impl Connection,
    character: u8,
    schedule: Schedule,
) -> io::Result<(u8, u8)> {
    handshake_with_level(stream, character, schedule, Level::default())
}

pub fn device_handshake(
    stream: &mut impl Connection,
    character: u8,
    schedule: Schedule,
    level: Level,
    song_format: u32,
) -> io::Result<(u8, u8)> {
    stream.write_all(DEVICE_HELLO)?;
    stream.write_all(&[character, schedule as u8, level.percent()])?;
    stream.write_all(&song_format.to_be_bytes())?;
    receive_welcome(stream)
}

pub fn handshake_with_level(
    stream: &mut impl Connection,
    character: u8,
    schedule: Schedule,
    level: Level,
) -> io::Result<(u8, u8)> {
    send_hello(stream, character, schedule, level)?;
    receive_welcome(stream)
}

/// Current leadership and the last confirmed transport settings.
#[derive(Clone)]
pub struct BandState {
    /// Character wire ID, or zero for unrestricted sessions.
    pub owner: u8,
    pub stopped: bool,
    pub leader: u8,
    pub song: String,
    pub tempo: transport::TempoPercent,
}

impl BandState {
    pub fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        let len =
            u16::try_from(self.song.len()).map_err(|_| io::Error::other("Song name too long"))?;
        writer.write_all(&[
            b'L',
            self.leader,
            self.owner,
            u8::from(self.stopped),
            self.tempo.value(),
        ])?;
        writer.write_all(&len.to_be_bytes())?;
        writer.write_all(self.song.as_bytes())
    }
}

pub enum Command {
    Version,
    Reload(String),
    BandState(BandState),
    Volume(volume::Levels),
    Rediscover,
    ReplaceSong,
    AssignTracks(Vec<u8>),
    ReadClock,
    Schedule {
        time_us: u64,
        beat: f64,
        tempo: transport::TempoPercent,
    },
    Hold {
        time_us: u64,
    },
    ConfirmAssignment,
    EndSession,
}

impl Command {
    pub fn read(reader: &mut impl Read) -> io::Result<Self> {
        let mut tag = [0];
        reader.read_exact(&mut tag)?;
        Ok(match tag[0] {
            b'I' => Self::Version,
            b'U' => Self::Reload(read_text(reader)?),
            b'V' => Self::Volume(volume::Levels::read(reader)?),
            b'R' => Self::Rediscover,
            b'L' => {
                let mut ids = [0; 2];
                reader.read_exact(&mut ids)?;
                let [leader, owner] = ids;
                if leader == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Invalid conductor ID",
                    ));
                }
                Self::BandState(BandState {
                    leader,
                    owner,
                    stopped: read_flag(reader, "Invalid stop flag")?,
                    tempo: transport::TempoPercent::read(reader)?,
                    song: read_text(reader)?,
                })
            }
            b'N' => Self::ReplaceSong,
            b'A' => Self::AssignTracks(receive_tracks(reader)?),
            b'S' => Self::ReadClock,
            b'P' => Self::Schedule {
                time_us: read_time(reader)?,
                beat: read_beat(reader)?,
                tempo: transport::TempoPercent::read(reader)?,
            },
            b'H' => Self::Hold {
                time_us: read_time(reader)?,
            },
            b'C' => Self::ConfirmAssignment,
            b'E' => Self::EndSession,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Unknown conductor command or incompatible protocol version",
                ));
            }
        })
    }

    pub fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Version => writer.write_all(b"I"),
            Self::Reload(digest) => {
                let size = u16::try_from(digest.len()).map_err(io::Error::other)?;
                writer.write_all(b"U")?;
                writer.write_all(&size.to_be_bytes())?;
                writer.write_all(digest.as_bytes())
            }
            Self::Volume(v) => writer.write_all(&[
                b'V',
                v.band.master.percent(),
                v.band.limit.percent(),
                v.player.percent(),
            ]),
            Self::Rediscover => writer.write_all(b"R"),
            Self::BandState(state) => state.write(writer),
            Self::ReplaceSong => writer.write_all(b"N"),
            Self::AssignTracks(tracks) => assign_tracks(writer, tracks),
            Self::ReadClock => writer.write_all(b"S"),
            Self::Schedule {
                time_us,
                beat,
                tempo,
            } => {
                writer.write_all(b"P")?;
                send_time(writer, *time_us)?;
                writer.write_all(&beat.to_be_bytes())?;
                writer.write_all(&[tempo.value()])
            }
            Self::Hold { time_us } => {
                writer.write_all(b"H")?;
                send_time(writer, *time_us)
            }
            Self::ConfirmAssignment => writer.write_all(b"C"),
            Self::EndSession => writer.write_all(b"E"),
        }
    }
}

const READY: &[u8; 6] = b"READY\n";

pub fn send_ready(writer: &mut impl Write) -> io::Result<()> {
    writer.write_all(READY)
}

pub fn expect_ready(reader: &mut impl Read) -> io::Result<()> {
    expect(reader, READY)
}

fn send_time(writer: &mut impl Write, time_us: u64) -> io::Result<()> {
    writer.write_all(&time_us.to_be_bytes())
}

pub fn send_applied(writer: &mut impl Write, applied: bool) -> io::Result<()> {
    writer.write_all(&[u8::from(applied)])
}

pub fn read_applied(reader: &mut impl Read) -> io::Result<bool> {
    read_flag(reader, "Invalid confirmation flag")
}

fn read_flag(reader: &mut impl Read, message: &'static str) -> io::Result<bool> {
    let mut flag = [0];
    reader.read_exact(&mut flag)?;
    match flag[0] {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(io::Error::new(io::ErrorKind::InvalidData, message)),
    }
}

fn expect<const N: usize>(reader: &mut impl Read, expected: &[u8; N]) -> io::Result<()> {
    let mut received = [0; N];
    reader.read_exact(&mut received)?;
    if &received != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Expected {}", String::from_utf8_lossy(expected).trim()),
        ));
    }
    Ok(())
}

/// Send an assignment without cloning the player's saved track list.
pub fn assign_tracks(writer: &mut impl Write, ids: &[u8]) -> io::Result<()> {
    let count = u8::try_from(ids.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Too many assigned tracks"))?;
    writer.write_all(&[b'A', 0, count])?;
    writer.write_all(ids)
}

pub fn send_song(writer: &mut impl Write, song: &[u8]) -> io::Result<()> {
    let len = u32::try_from(song.len()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Song exceeds protocol size limit",
        )
    })?;
    writer.write_all(&len.to_be_bytes())?;
    writer.write_all(song)
}

fn receive_tracks(reader: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut count = [0; 2];
    reader.read_exact(&mut count)?;
    let count = usize::from(u16::from_be_bytes(count));
    if count > usize::from(u8::MAX) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Too many assigned tracks",
        ));
    }
    let mut ids = vec![0; count];
    reader.read_exact(&mut ids)?;
    Ok(ids)
}

pub fn receive_song(
    reader: &mut impl Read,
    max_bytes: u64,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut size = [0; 4];
    reader.read_exact(&mut size)?;
    let size = u32::from_be_bytes(size);
    if u64::from(size) > max_bytes {
        return Err("Song exceeds the size limit".into());
    }
    let mut bytes = vec![0; size as usize];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_beat(reader: &mut impl Read) -> io::Result<f64> {
    let beat = f64::from_bits(read_time(reader)?);
    if !beat.is_finite() || beat < 0. {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid scheduled beat",
        ));
    }
    Ok(beat)
}

fn read_time(reader: &mut impl Read) -> io::Result<u64> {
    let mut bytes = [0; 8];
    reader.read_exact(&mut bytes)?;
    Ok(u64::from_be_bytes(bytes))
}

fn send_request(
    stream: &mut impl Connection,
    greeting: &[u8],
    fields: &[&[u8]],
) -> Result<(), Box<dyn Error>> {
    stream.write_all(greeting)?;
    for field in fields {
        stream.write_all(field)?;
    }
    // A completed write does not tell us whether the conductor applied the command.
    let message = read_text(stream).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Request sent, outcome unknown. Could not read conductor reply: {error}"),
        )
    })?;
    if !message.is_empty() {
        return Err(message.into());
    }
    Ok(())
}

fn read_text(reader: &mut impl Read) -> io::Result<String> {
    let mut length = [0; 2];
    reader.read_exact(&mut length)?;
    let mut bytes = vec![0; usize::from(u16::from_be_bytes(length))];
    reader.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub fn reply_text(writer: &mut impl Write, text: &str) -> io::Result<()> {
    let Ok(length) = u16::try_from(text.len()) else {
        return reply(writer, Err("Response exceeds 65535 bytes".into()));
    };
    reply(writer, Ok(()))?;
    writer.write_all(&length.to_be_bytes())?;
    writer.write_all(text.as_bytes())
}

pub fn reply(writer: &mut impl Write, result: Result<(), Box<dyn Error>>) -> io::Result<()> {
    let Err(error) = result else {
        return writer.write_all(&0u16.to_be_bytes());
    };
    // A zero length is reserved for success. Always send a valid error frame.
    let message = error.to_string();
    let text = match message.len() {
        0 => "Command failed without an error message",
        n if n > u16::MAX as usize => "Command failed. Error message exceeds 65535 bytes",
        _ => &message,
    };
    writer.write_all(&(text.len() as u16).to_be_bytes())?;
    writer.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_commands_never_encode_a_success_reply() {
        for message in [String::new(), "x".repeat(65536)] {
            let mut bytes = Vec::new();
            reply(&mut bytes, Err(message.into())).unwrap();
            assert!(!read_text(&mut bytes.as_slice()).unwrap().is_empty());
        }
    }

    #[test]
    fn welcome_reply_keeps_the_existing_wire_format() {
        let mut bytes = Vec::new();
        send_welcome(&mut bytes, 2, 1).unwrap();
        assert_eq!(bytes, b"WELCOME\n\x02\x01");
        assert_eq!(receive_welcome(&mut bytes.as_slice()).unwrap(), (2, 1));
    }

    #[test]
    fn schedule_carries_tempo_without_consuming_the_next_command() {
        let mut bytes = Vec::new();
        Command::Schedule {
            time_us: 500,
            beat: 4.25,
            tempo: transport::TempoPercent::new(80).unwrap(),
        }
        .write(&mut bytes)
        .unwrap();
        Command::ConfirmAssignment.write(&mut bytes).unwrap();
        let mut reader = bytes.as_slice();
        assert!(
            matches!(Command::read(&mut reader).unwrap(),Command::Schedule{time_us:500,beat:4.25,tempo} if tempo.value()==80)
        );
        assert!(matches!(
            Command::read(&mut reader).unwrap(),
            Command::ConfirmAssignment
        ));
    }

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
    fn invalid_beats_cannot_reach_the_audio_clock() {
        for invalid in [f64::NAN, f64::INFINITY, -1.] {
            let mut bytes = vec![b'P'];
            bytes.extend(0_u64.to_be_bytes());
            bytes.extend(invalid.to_be_bytes());
            bytes.push(100);
            assert!(
                matches!(Command::read(&mut &bytes[..]),Err(e) if e.kind()==io::ErrorKind::InvalidData)
            );
        }
    }

    #[test]
    fn rejects_invalid_confirmations_and_oversized_assignments() {
        assert_eq!(
            read_applied(&mut &[2][..]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let mut bytes = Vec::new();
        assert!(assign_tracks(&mut bytes, &[1; 256]).is_err());
        assert!(bytes.is_empty());
        assign_tracks(&mut bytes, &[1, 3]).unwrap();
        assert_eq!(bytes, b"A\0\x02\x01\x03");
    }

    #[test]
    fn rejects_missing_or_invalid_membership_fields() {
        for mut payload in [b"\x02".as_slice(), b"\x02?"] {
            assert!(receive_hello(&mut payload).is_err());
        }
        assert_eq!(
            read_clock(&mut &b"\x02"[..]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn handshake_rejects_missing_id() {
        assert_eq!(
            receive_hello(&mut &[][..]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn hello_carries_character_and_schedule() {
        let character = 2;
        let mut bytes = Vec::new();
        send_hello(
            &mut bytes,
            character,
            Schedule::NextBeat,
            Level::new(42).unwrap(),
        )
        .unwrap();
        assert_eq!(&bytes[..HELLO.len()], HELLO);
        assert_eq!(&bytes[HELLO.len()..], &[character, b'B', 42]);
        let mut reader = &bytes[HELLO.len()..];
        assert_eq!(
            receive_hello(&mut reader).unwrap(),
            (character, Schedule::NextBeat, Level::new(42).unwrap())
        );
        assert!(reader.is_empty());
    }
}
