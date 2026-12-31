//! Hardware defaults are read once and never written back by the figurine.
use super::{Args, InputMode, StatusMode};
use engine::character::Character;
use figurine::settings;
use serde::{Deserialize, Deserializer};
use std::path::Path;

pub(super) const DEFAULT_PATH: &str = ".figurine/device.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DeviceConfig {
    #[serde(deserialize_with = "character")]
    pub(super) character: Character,
    #[serde(default, deserialize_with = "hardware")]
    pub(super) hardware: Option<String>,
    #[serde(default)]
    pub(super) input: InputMode,
    #[serde(default)]
    pub(super) status: StatusMode,
}

fn hardware<'de, D: Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    let id = String::deserialize(value)?;
    device::hardware(&id).map_err(serde::de::Error::custom)?;
    Ok(Some(id))
}

fn character<'de, D: Deserializer<'de>>(value: D) -> Result<Character, D::Error> {
    String::deserialize(value)?
        .parse()
        .map_err(serde::de::Error::custom)
}

impl DeviceConfig {
    pub(super) fn resolve(args: &Args) -> Result<Self, String> {
        let file: Option<Self> = match &args.config {
            Some(path) => settings::read(path).map(Some),
            None => settings::optional(Path::new(DEFAULT_PATH)),
        }
        .map_err(|e| format!("Cannot read device configuration: {e}"))?;

        let (character, hardware, input, status) = match file {
            Some(device) => (
                Some(device.character),
                device.hardware,
                device.input,
                device.status,
            ),
            None => (None, None, InputMode::default(), StatusMode::default()),
        };
        Ok(Self {
            hardware,
            character: args
                .character
                .or(character)
                .ok_or_else(|| format!("Supply --character or set character in {DEFAULT_PATH}"))?,
            input: args.input.unwrap_or(input),
            status: args.status.unwrap_or(status),
        })
    }
}
