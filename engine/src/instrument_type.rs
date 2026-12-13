//! Musical roles are classified independently of a player's sound preset.
use crate::presets::InstrumentKind;
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Family {
    Percussion,
    Voices,
    Strings,
    Keys,
    Synths,
}

impl Family {
    pub const ALL: [Self; 5] = [
        Self::Percussion,
        Self::Voices,
        Self::Strings,
        Self::Keys,
        Self::Synths,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Percussion => "percussion",
            Self::Voices => "voices",
            Self::Strings => "strings",
            Self::Keys => "keys",
            Self::Synths => "synths",
        }
    }
}

impl FromStr for Family {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|family| family.name().eq_ignore_ascii_case(value))
            .ok_or_else(|| {
                format!(
                    "Unknown instrument family {value:?}; choose {}",
                    Self::ALL.map(Self::name).join(", ")
                )
            })
    }
}

/// A track's job in the arrangement, independent of the notes it plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackRole {
    Lead,
    Chordal,
    Bass,
    Percussion,
}

impl TrackRole {
    pub const fn for_instrument(kind: InstrumentKind) -> Self {
        match kind {
            InstrumentKind::Lead | InstrumentKind::LeadVoice => Self::Lead,
            InstrumentKind::Bass => Self::Bass,
            InstrumentKind::Kick
            | InstrumentKind::Snare
            | InstrumentKind::HiHat
            | InstrumentKind::NoiseTom => Self::Percussion,
            _ => Self::Chordal,
        }
    }
}

#[derive(Clone, Copy)]
pub struct InstrumentType {
    pub family: Family,
    branches: &'static [&'static str],
}

impl InstrumentType {
    /// Includes the family at the root.
    pub const MAX_DEPTH: usize = 8;

    pub fn branches(self) -> &'static [&'static str] {
        self.branches
    }

    pub const fn new(family: Family, branches: &'static [&'static str]) -> Self {
        assert!(branches.len() < Self::MAX_DEPTH);
        Self { family, branches }
    }
}

impl InstrumentKind {
    pub const fn instrument_type(self) -> InstrumentType {
        use Family::*;
        match self {
            Self::Kick => InstrumentType::new(Percussion, &["drumset", "kick"]),
            Self::Snare => InstrumentType::new(Percussion, &["drumset", "snare"]),
            Self::HiHat => InstrumentType::new(Percussion, &["drumset", "hi-hat"]),
            Self::NoiseTom => InstrumentType::new(Percussion, &["electronic", "noise-tom"]),
            Self::LeadVoice => InstrumentType::new(Voices, &["lead"]),
            Self::HarmonyVoice => InstrumentType::new(Voices, &["backing", "harmony"]),
            Self::OohVoice => InstrumentType::new(Voices, &["backing", "ooh"]),
            Self::Bass => InstrumentType::new(Strings, &["bass"]),
            Self::Guitar => InstrumentType::new(Strings, &["guitar"]),
            Self::Keys => InstrumentType::new(Keys, &["keyboard"]),
            Self::Piano => InstrumentType::new(Keys, &["keyboard", "piano"]),
            Self::Lead => InstrumentType::new(Synths, &["lead"]),
            Self::Pad => InstrumentType::new(Synths, &["pad"]),
            Self::Pluck => InstrumentType::new(Synths, &["pluck"]),
        }
    }
}
