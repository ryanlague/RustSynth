use super::Assignment;
use crate::{character::CharacterName, song::Song};
use std::fmt::Write;

/// Format one row per assigned track, grouped by player and sorted by track ID.
///
/// Each assignment must refer to a player and track in this session.
pub fn format_table(
    song: &Song,
    parts: &[Assignment],
    player_info: impl Fn(u8) -> CharacterName,
) -> String {
    let players: Vec<_> = parts
        .iter()
        .map(|part| {
            let name = player_info(part.player_id);
            let set = name.character.instruments();
            (name.to_string(), set, set.drums.name())
        })
        .collect();
    let width = players
        .iter()
        .map(|(name, ..)| name.len())
        .max()
        .unwrap_or(0)
        .max("Player".len());
    let preset_width = players
        .iter()
        .flat_map(|(_, set, drums)| {
            [
                set.lead.name().len(),
                set.chordal.name().len(),
                set.bass.name().len(),
                drums.len(),
            ]
        })
        .max()
        .unwrap_or(0)
        .max("Sound".len());
    let mut output = format!(
        "Track assignments\n{:<width$}  {:<preset_width$}  Family      Track  Instrument\n{}  {}  ----------  -----  ----------",
        "Player",
        "Sound",
        "-".repeat(width),
        "-".repeat(preset_width)
    );
    for (part, (name, set, drums)) in parts.iter().zip(players) {
        let mut ids = part.track_ids.clone();
        ids.sort_unstable();
        for id in ids {
            let track = song
                .tracks
                .iter()
                .find(|track| track.id == id)
                .expect("assigned track belongs to the validated song");
            let slot = song
                .instrument(track.instrument_id)
                .expect("assigned instrument belongs to the validated song");
            let family = slot.instrument_type().family.name();
            let preset = if track.audio.is_some() {
                "WAV".to_owned()
            } else {
                set.pitched_voice(track.resolved_role(slot.kind))
                    .map_or_else(|| drums.clone(), |voice| voice.name())
            };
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
    fn shows_harmony_labels_and_doubled_tracks_in_order() {
        let song = crate::storage::songs::get("hey_jude").unwrap();
        let table = format_table(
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
            |id| CharacterName {
                character: "Wren".parse().unwrap(),
                number: id,
            },
        );
        assert_eq!(
            table.lines().skip(3).collect::<Vec<_>>(),
            [
                "Wren    Marimba      voices      2      Lower harmony",
                "Wren    Marimba      voices      3      Upper harmony",
                "Wren 2  Marimba      voices      3      Upper harmony",
            ]
        );
    }
}
