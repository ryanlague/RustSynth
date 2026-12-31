//! Immediate gain controls, independent of the musical transport.
use std::io;

pub const GREETING: &[u8; 6] = b"VOLM1\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Level(u8);

impl Default for Level {
    fn default() -> Self {
        Self(100)
    }
}

impl Level {
    pub fn new(percent: u8) -> io::Result<Self> {
        if percent > 100 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Volume must be 0–100 percent",
            ));
        }
        Ok(Self(percent))
    }

    pub fn percent(self) -> u8 {
        self.0
    }

    pub(crate) fn read(reader: &mut impl io::Read) -> io::Result<Self> {
        let mut value = [0];
        reader.read_exact(&mut value)?;
        Self::new(value[0])
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BandVolume {
    pub master: Level,
    pub limit: Level,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Levels {
    pub band: BandVolume,
    pub player: Level,
}

impl Levels {
    pub fn gain(self) -> f32 {
        f32::from(self.band.master.min(self.band.limit).percent())
            * f32::from(self.player.percent())
            / 10_000.0
    }

    pub(crate) fn read(reader: &mut impl io::Read) -> io::Result<Self> {
        Ok(Self {
            band: BandVolume {
                master: Level::read(reader)?,
                limit: Level::read(reader)?,
            },
            player: Level::read(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Master(Level),
    Limit(Level),
    Player(u8, Level),
}

impl Change {
    pub(crate) fn read(reader: &mut impl io::Read) -> io::Result<Self> {
        let mut target = [0; 2];
        reader.read_exact(&mut target)?;
        let level = Level::read(reader)?;
        match target {
            [b'M', 0] => Ok(Self::Master(level)),
            [b'L', 0] => Ok(Self::Limit(level)),
            [b'P', id] if id != 0 => Ok(Self::Player(id, level)),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid volume target",
            )),
        }
    }

    pub fn request(
        self,
        stream: &mut impl crate::Connection,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let bytes = match self {
            Self::Master(level) => [b'M', 0, level.percent()],
            Self::Limit(level) => [b'L', 0, level.percent()],
            Self::Player(id, level) => [b'P', id, level.percent()],
        };
        crate::send_request(stream, GREETING, &[&bytes])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;

    #[test]
    fn invalid_targets_and_levels_are_rejected() {
        for bytes in [[b'P', 0, 50], [b'M', 2, 50], [b'L', 0, 101], [b'?', 0, 50]] {
            assert!(Change::read(&mut &bytes[..]).is_err());
        }
        for bytes in [[101, 0, 0], [0, 101, 0], [0, 0, 101]] {
            assert!(Levels::read(&mut &bytes[..]).is_err());
        }
    }

    #[test]
    fn volume_is_framed_and_capped_before_player_scaling() {
        let levels = Levels::read(&mut &[80, 60, 50][..]).unwrap();
        assert_eq!(levels.gain(), 0.3);
        assert_eq!(Levels::default().gain(), 1.);
        let mut bytes = vec![];
        Command::Volume(levels).write(&mut bytes).unwrap();
        assert_eq!(bytes, [b'V', 80, 60, 50]);
        assert!(matches!(Command::read(&mut &bytes[..]).unwrap(),Command::Volume(v) if v==levels));
    }
}
