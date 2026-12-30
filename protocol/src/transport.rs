use crate::Schedule;
use std::{error::Error, io};

pub const SCHEDULED_GREETING: &[u8; 6] = b"PLAY2\n";
pub const GREETING: &[u8; 6] = b"PLAY1\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TempoPercent(u8);

impl TempoPercent {
    pub fn new(percent: u8) -> io::Result<Self> {
        if !(25..=200).contains(&percent) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Tempo must be 25–200 percent",
            ));
        }
        Ok(Self(percent))
    }

    pub fn value(self) -> u8 {
        self.0
    }

    pub(crate) fn read(reader: &mut impl io::Read) -> io::Result<Self> {
        let mut byte = [0];
        reader.read_exact(&mut byte)?;
        Self::new(byte[0])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Play,
    Pause,
    Stop,
    Toggle,
    TransferLeadership(u8),
    NextSong,
    PreviousSong,
    Tempo(TempoPercent),
}

pub fn read_request(
    reader: &mut impl io::Read,
    greeting: &[u8; 6],
) -> io::Result<(Action, Schedule)> {
    let schedule = match greeting {
        GREETING => None,
        SCHEDULED_GREETING => Some(Schedule::read(reader)?),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unknown transport greeting",
            ));
        }
    };
    let action = Action::read(reader)?;
    Ok((
        action,
        schedule.unwrap_or_else(|| action.default_schedule()),
    ))
}

impl Action {
    pub fn default_schedule(self) -> Schedule {
        match self {
            Self::NextSong | Self::PreviousSong => Schedule::DEFAULT_SONG_CHANGE,
            _ => Schedule::DEFAULT_TRANSPORT,
        }
    }

    fn read(reader: &mut impl io::Read) -> io::Result<Self> {
        let mut tag = [0];
        reader.read_exact(&mut tag)?;
        match tag[0] {
            b'P' => Ok(Self::Play),
            b'H' => Ok(Self::Pause),
            b'S' => Ok(Self::Stop),
            b'L' => {
                reader.read_exact(&mut tag)?;
                Ok(Self::TransferLeadership(tag[0]))
            }
            b'T' => Ok(Self::Toggle),
            b'N' => Ok(Self::NextSong),
            b'B' => Ok(Self::PreviousSong),
            b'%' => TempoPercent::read(reader).map(Self::Tempo),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unknown transport command",
            )),
        }
    }

    pub fn request(self, conductor: &mut impl super::Connection) -> Result<(), Box<dyn Error>> {
        self.request_at(conductor, self.default_schedule())
    }

    pub fn request_at(
        self,
        conductor: &mut impl super::Connection,
        schedule: Schedule,
    ) -> Result<(), Box<dyn Error>> {
        let bytes: &[u8] = match self {
            Self::Play => b"P",
            Self::Pause => b"H",
            Self::Stop => b"S",
            Self::Toggle => b"T",
            Self::TransferLeadership(id) => &[b'L', id],
            Self::NextSong => b"N",
            Self::PreviousSong => b"B",
            Self::Tempo(percent) => &[b'%', percent.value()],
        };
        if schedule == self.default_schedule() {
            super::send_request(conductor, GREETING, &[bytes])
        } else {
            super::send_request(conductor, SCHEDULED_GREETING, &[&[schedule as u8], bytes])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_missing_or_unknown_schedules() {
        for (greeting, mut payload) in [
            (SCHEDULED_GREETING, b"".as_slice()),
            (SCHEDULED_GREETING, b"?P"),
            (GREETING, b"A"),
            (GREETING, b"A?"),
        ] {
            assert!(read_request(&mut payload, greeting).is_err());
        }
    }

    #[test]
    fn tempo_requires_a_valid_percentage_byte() {
        for percent in [0, 24, 201, 255] {
            assert!(Action::read(&mut [b'%', percent].as_slice()).is_err());
        }
        assert_eq!(
            Action::read(&mut &b"%d"[..]).unwrap(),
            Action::Tempo(TempoPercent::new(100).unwrap())
        );
    }

    #[test]
    fn reads_one_action_at_a_time() {
        let mut bytes = &b"PHSTNB?"[..];
        for action in [
            Action::Play,
            Action::Pause,
            Action::Stop,
            Action::Toggle,
            Action::NextSong,
            Action::PreviousSong,
        ] {
            assert_eq!(Action::read(&mut bytes).unwrap(), action);
        }
        assert_eq!(
            Action::read(&mut bytes).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
