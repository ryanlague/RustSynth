use std::{error::Error, io};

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
    NextSong,
    PreviousSong,
    Tempo(TempoPercent),
}

impl Action {
    pub fn read(reader: &mut impl io::Read) -> io::Result<Self> {
        let mut tag = [0];
        reader.read_exact(&mut tag)?;
        match tag[0] {
            b'P' => Ok(Self::Play),
            b'H' => Ok(Self::Pause),
            b'S' => Ok(Self::Stop),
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
        let bytes: &[u8] = match self {
            Self::Play => b"P",
            Self::Pause => b"H",
            Self::Stop => b"S",
            Self::Toggle => b"T",
            Self::NextSong => b"N",
            Self::PreviousSong => b"B",
            Self::Tempo(percent) => &[b'%', percent.value()],
        };
        super::send_request(conductor, GREETING, &[bytes])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
