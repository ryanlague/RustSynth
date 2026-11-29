//! Configurable note inputs, independent of synth audio and mixer routing.
use crate::config;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct InputId(pub u8);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum InputKind {
    UpperKeys,
    LowerKeys,
}
impl InputKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::UpperKeys => "Upper Keys",
            Self::LowerKeys => "Lower Keys",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct InputConfig {
    pub id: InputId,
    pub name: String,
    pub kind: InputKind,
}
// Stable default ID; an input’s type is stored separately and can be changed.
pub(crate) const DEFAULT_INPUT_ID: InputId = InputId(1);
#[cfg(test)]
pub(crate) const SECOND_INPUT_ID: InputId = InputId(2);
impl InputId {
    pub fn index(self) -> Option<usize> {
        usize::from(self.0)
            .checked_sub(1)
            .filter(|index| *index < config::MAX_INPUTS)
    }
    pub fn note_id(self, key: u8) -> u16 {
        (u16::from(self.0) << u8::BITS) | u16::from(key)
    }
}
impl Default for InputId {
    fn default() -> Self {
        DEFAULT_INPUT_ID
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NoteRoute {
    pub input: InputId,
    pub synth_id: u8,
}
pub(crate) fn default_inputs() -> Vec<InputConfig> {
    vec![InputConfig {
        id: DEFAULT_INPUT_ID,
        name: "Input 1".into(),
        kind: InputKind::UpperKeys,
    }]
}
pub(crate) fn default_routes(synth_id: u8) -> Vec<NoteRoute> {
    vec![NoteRoute {
        input: DEFAULT_INPUT_ID,
        synth_id,
    }]
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoutingError {
    InputLimit,
    ConnectionLimit,
    UnknownInput,
    UnknownSynth,
}
impl RoutingError {
    pub fn message(self) -> String {
        match self {
            Self::InputLimit => {
                format!("Input limit reached: maximum {} inputs", config::MAX_INPUTS)
            }
            Self::ConnectionLimit => format!(
                "Each input can connect to at most {} synths",
                config::MAX_SYNTHS_PER_INPUT
            ),
            Self::UnknownInput => "Note route refers to an input that does not exist".into(),
            Self::UnknownSynth => "Note route refers to a synth that does not exist".into(),
        }
    }
}
const _: () = assert!(config::MAX_INPUTS > 0 && config::MAX_INPUTS <= u8::MAX as usize);
const _: () =
    assert!(config::MAX_SYNTHS_PER_INPUT > 0 && config::MAX_SYNTHS_PER_INPUT <= u8::MAX as usize);
