//! First message on a new connection. Each client waits for a reply before continuing.
use crate::{HELLO, Schedule, catalog, receive_hello, song_change, transport};
use std::io::{self, Read};

#[derive(Debug)]
pub enum Request {
    Status,
    Version(bool),
    EndSession,
    RemovePlayer(u8),
    Join(u8, Schedule, crate::volume::Level, Option<u32>),
    Volume(crate::volume::Change),
    List(catalog::Category),
    Song(String, Schedule),
    Transport(transport::Action, Schedule),
}

impl Request {
    /// The longest request includes a schedule, a length byte and a song ID.
    pub const MAX_BYTES: usize = HELLO.len() + 2 + u8::MAX as usize;

    pub fn read(reader: &mut impl Read) -> io::Result<Self> {
        let mut greeting = [0; HELLO.len()];
        reader.read_exact(&mut greeting)?;
        match &greeting {
            crate::session::STATUS => Ok(Self::Status),
            crate::session::END => Ok(Self::EndSession),
            crate::session::REMOVE => {
                let mut id = [0];
                reader.read_exact(&mut id)?;
                Ok(Self::RemovePlayer(id[0]))
            }
            crate::volume::GREETING => crate::volume::Change::read(reader).map(Self::Volume),
            crate::session::VERSION => Ok(Self::Version(false)),
            crate::session::VERSIONS => Ok(Self::Version(true)),
            HELLO | crate::DEVICE_HELLO => {
                let (id, schedule, level) = receive_hello(reader)?;
                let format = if &greeting == crate::DEVICE_HELLO {
                    let mut bytes = [0; 4];
                    reader.read_exact(&mut bytes)?;
                    Some(u32::from_be_bytes(bytes))
                } else {
                    None
                };
                Ok(Self::Join(id, schedule, level, format))
            }
            catalog::GREETING => catalog::Category::read(reader).map(Self::List),
            song_change::GREETING | song_change::SCHEDULED_GREETING => {
                song_change::read_request(reader, &greeting)
                    .map(|(name, schedule)| Self::Song(name, schedule))
            }
            transport::GREETING | transport::SCHEDULED_GREETING => {
                transport::read_request(reader, &greeting)
                    .map(|(action, schedule)| Self::Transport(action, schedule))
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unknown session greeting or incompatible figurine version",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extended_handshake_requires_a_complete_song_format() {
        let mut data = b"DEV10\n\x02N\x64\0\0\0\x03".as_slice();
        assert!(matches!(
            Request::read(&mut data).unwrap(),
            Request::Join(2, _, _, Some(3))
        ));
        assert!(data.is_empty());
        assert!(Request::read(&mut b"DEV10\n\x02N\x64\0".as_slice()).is_err());
        assert!(matches!(
            Request::read(&mut b"HEL10\n\x02N\x64".as_slice()).unwrap(),
            Request::Join(2, _, _, None)
        ));
    }
}
