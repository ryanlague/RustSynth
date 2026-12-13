use super::file_system;
use crate::{config, mixer::MixerConfig};

pub const DIRECTORY: &str = "data/mixers";

pub fn get(id: &str) -> Result<MixerConfig, String> {
    read(&file_system::named_path(DIRECTORY, id, ".json")?)
}

pub fn names() -> Result<Vec<String>, String> {
    file_system::names(DIRECTORY, ".json")
}

pub fn write(path: &str, mixer: &MixerConfig) -> Result<(), String> {
    mixer.validate(config::MAX_OUTPUT_CHANNELS)?;
    file_system::write(path, mixer)
}

pub fn read(path: &str) -> Result<MixerConfig, String> {
    let mixer: MixerConfig = serde_json::from_reader(file_system::open(path, "Mixer profile")?)
        .map_err(|e| e.to_string())?;
    mixer.validate(config::MAX_OUTPUT_CHANNELS)?;
    Ok(mixer)
}
