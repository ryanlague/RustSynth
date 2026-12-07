//! Plain-text assignment table shared by the host and bandmate terminals.
use crate::{assignment::Assignment, character::CharacterName};
use rust_synth_engine::{instrument_set::InstrumentSet, project::Project};
use std::fmt::Write;

pub(super) fn table(
    song: &Project,
    parts: &[Assignment],
    player_info: impl Fn(u8) -> (CharacterName, InstrumentSet),
) -> String {
    let players: Vec<_> = parts
        .iter()
        .map(|part| {
            let (name, set) = player_info(part.player_id);
            (name.to_string(), set.name())
        })
        .collect();
    let width = players
        .iter()
        .map(|(name, _)| name.len())
        .max()
        .unwrap_or(0)
        .max("Player".len());
    let preset_width = players
        .iter()
        .map(|(_, preset)| preset.len())
        .max()
        .unwrap_or(0)
        .max("Preset".len());
    let mut output = format!(
        "Track assignments\n{:<width$}  {:<preset_width$}  Family      Track  Instrument\n{}  {}  ----------  -----  ----------",
        "Player",
        "Preset",
        "-".repeat(width),
        "-".repeat(preset_width)
    );
    for (part, (name, preset)) in parts.iter().zip(players) {
        let mut ids = part.track_ids.clone();
        ids.sort_unstable();
        for id in ids {
            let slot = song
                .track_instrument(id)
                .expect("assigned track belongs to the validated song");
            let family = slot.kind.instrument_type().family.name();
            let label = slot.label().replace(char::is_control, " ");
            write!(
                output,
                "\n{:<width$}  {:<preset_width$}  {:<10}  {:<5}  {}",
                name, preset, family, id, label
            )
            .unwrap();
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_shared_instrument_labels_and_doubled_tracks_in_order() {
        let song = Project::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../data/projects/hey_jude.rustsynth.json"
        ))
        .unwrap();
        let log = table(
            &song,
            &[
                Assignment {
                    player_id: 1,
                    track_ids: vec![3, 2],
                },
                Assignment {
                    player_id: 2,
                    track_ids: vec![3],
                },
            ],
            |id| {
                (
                    CharacterName {
                        character: "Wren".parse().unwrap(),
                        number: id,
                    },
                    if id == 1 {
                        InstrumentSet::Marimba
                    } else {
                        InstrumentSet::ReedOrgan
                    },
                )
            },
        );
        assert_eq!(
            log.lines().skip(3).collect::<Vec<_>>(),
            [
                "Wren    marimba     voices      2      Harmony voice",
                "Wren    marimba     voices      3      Harmony voice",
                "Wren 2  reed-organ  voices      3      Harmony voice",
            ]
        );
    }
}
