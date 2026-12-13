//! Musical timing requested by a controller or bandmate.
use std::{fmt, io, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Schedule {
    Immediate = b'I',
    NextNote = b'N',
    NextBeat = b'B',
    LoopBoundary = b'L',
}

impl Schedule {
    pub const DEFAULT_TRANSPORT: Self = Self::Immediate;
    pub const DEFAULT_SONG_CHANGE: Self = Self::LoopBoundary;
    pub const DEFAULT_MEMBERSHIP: Self = Self::NextNote;

    const ALL: [Self; 4] = [
        Self::Immediate,
        Self::NextNote,
        Self::NextBeat,
        Self::LoopBoundary,
    ];

    pub fn names() -> String {
        Self::ALL.map(Self::label).join(", ")
    }

    fn label(self) -> &'static str {
        match self {
            Self::Immediate => "immediate",
            Self::NextNote => "next-note",
            Self::NextBeat => "next-beat",
            Self::LoopBoundary => "loop-boundary",
        }
    }

    pub(crate) fn read(reader: &mut impl io::Read) -> io::Result<Self> {
        let mut tag = [0];
        reader.read_exact(&mut tag)?;
        Self::ALL
            .into_iter()
            .find(|&s| s as u8 == tag[0])
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Unknown schedule"))
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for Schedule {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|s| s.label() == value)
            .ok_or_else(|| format!("Choose {}", Self::names()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_schedule_round_trips_through_text_and_wire_format() {
        for schedule in Schedule::ALL {
            assert_eq!(schedule.to_string().parse::<Schedule>().unwrap(), schedule);
            assert_eq!(
                Schedule::read(&mut &[schedule as u8][..]).unwrap(),
                schedule
            );
        }
    }
}
