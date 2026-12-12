use std::{error::Error, io};

pub const GREETING: &[u8; 6] = b"PLAY1\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Action {
    Play = b'P',
    Pause = b'H',
    Stop = b'S',
    Toggle = b'T',
    NextSong = b'N',
    PreviousSong = b'B',
}

impl Action {
    pub fn read(reader: &mut impl io::Read) -> io::Result<Self> {
        let mut tag = [0];
        reader.read_exact(&mut tag)?;
        [
            Self::Play,
            Self::Pause,
            Self::Stop,
            Self::Toggle,
            Self::NextSong,
            Self::PreviousSong,
        ]
        .into_iter()
        .find(|action| *action as u8 == tag[0])
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Unknown transport command"))
    }

    pub fn request(self, conductor: &mut impl super::Connection) -> Result<(), Box<dyn Error>> {
        super::send_request(conductor, GREETING, &[&[self as u8]])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
