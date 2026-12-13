use super::{Assignment, AssignmentTrack};
use crate::character::Character;
use crate::presets::InstrumentKind;
use crate::{instrument_type::Family, song::Song};

fn read_song(name: &str) -> Song {
    crate::storage::songs::get(name).unwrap()
}

#[test]
fn linnets_cover_every_piano_part_once() {
    for project in ["fur_elise", "bwv_847"] {
        let song = read_song(project);
        check_piano_parts(&song);
    }
}

#[test]
fn fur_elise_separates_the_melodies_then_the_harmony() {
    let song = read_song("fur_elise");
    let tracks = AssignmentTrack::from_song(&song).unwrap();
    for count in 2..=6 {
        let players: Vec<_> = (1..=count).map(|id| (id, Family::Keys)).collect();
        let parts = Assignment::distribute(&tracks, &players).unwrap();
        let owner = |id: u8| {
            parts
                .iter()
                .find(|p| p.track_ids.contains(&id))
                .unwrap()
                .player_id
        };
        assert_ne!(owner(1), owner(2));
        assert_ne!(owner(1), owner(6));
        assert_eq!(owner(2) == owner(6), count == 2);
    }
}

fn check_piano_parts(song: &Song) {
    let linnet: Character = "Linnet".parse().unwrap();
    assert_eq!(linnet.wire_id(), 9);
    assert_eq!(linnet.preferred_family(), Family::Keys);
    let tracks = AssignmentTrack::from_song(song).unwrap();
    for track in &song.tracks {
        let instrument = song.track_instrument(track.id).unwrap();
        let role = track.resolved_role(instrument.kind);
        let sound = linnet.instruments().sound(instrument.kind, role);
        assert_eq!(
            sound.oscillators,
            InstrumentKind::Piano.preset().settings.oscillators
        );
        assert_eq!(sound.octave_shift, 0);
        assert!(!track.events.is_empty());
    }
    for count in 1..=tracks.len() as u8 {
        let players: Vec<_> = (1..=count)
            .map(|id| (id, linnet.preferred_family()))
            .collect();
        let parts = Assignment::distribute(&tracks, &players).unwrap();
        assert_eq!(parts.len(), count as usize);
        assert!(parts.iter().all(|p| !p.track_ids.is_empty()));
        let mut ids: Vec<_> = parts.into_iter().flat_map(|p| p.track_ids).collect();
        ids.sort_unstable();
        assert_eq!(ids, (1..=tracks.len() as u8).collect::<Vec<_>>());
    }
}

// IDs are in musical priority order, independent of their order on disk.
const SONGS: &[(&str, &[u8])] = &[
    ("bwv_847", &[1, 5, 4, 2, 3]),
    ("clockwork_march", &[7, 10, 6]),
    ("dammit", &[8, 7, 5]),
    ("dreidel", &[7, 8, 1]),
    ("frere_jacques", &[1, 2, 3, 4]),
    ("fur_elise", &[2, 1, 6]),
    ("hey_jude", &[1, 2, 3]),
    ("night_drive", &[6, 10, 4]),
    ("ode_to_joy", &[1, 6, 3]),
    ("paper_lanterns", &[4, 8, 5]),
];
#[test]
fn bundled_songs_share_featured_lines_before_doubling() {
    for &(name, featured) in SONGS {
        let song = read_song(name);
        let tracks = AssignmentTrack::from_song(&song).unwrap();
        for track in &song.tracks {
            assert!(
                !track.events.is_empty() && !track.muted && track.volume > 0.0,
                "{name} has a silent part"
            );
        }
        for count in 1..=8 {
            for family in Family::ALL.into_iter().map(Some).chain([None]) {
                let players: Vec<_> = (0..count)
                    .map(|i| {
                        (
                            (i + 1) as u8,
                            family.unwrap_or(Family::ALL[i % Family::ALL.len()]),
                        )
                    })
                    .collect();
                let parts = Assignment::distribute(&tracks, &players).unwrap();
                assert_eq!(parts.len(), count);
                let mut ids = Vec::new();
                let top = &featured[..count.min(featured.len())];
                for part in parts {
                    assert!(!part.track_ids.is_empty(), "{name} left a player idle");
                    assert!(
                        part.track_ids.iter().filter(|id| top.contains(id)).count() <= 1,
                        "{name} combined featured parts for {players:?}"
                    );
                    ids.extend(part.track_ids);
                }
                assert_eq!(ids.len(), count.max(tracks.len()));
                assert!(
                    tracks.iter().all(|t| ids.contains(&t.id)),
                    "{name} lost a part"
                );
            }
        }
    }
}

#[test]
fn every_character_can_sound_the_first_note_of_each_part() {
    use crate::live_engine::LoopMonitor;
    for &(name, _) in SONGS {
        let mut song = read_song(name);
        song.click_enabled = false;
        for track in &song.tracks {
            let onset = track.events.first().expect("empty part").position_beats;
            for character in (1..=u8::MAX).map_while(Character::from_wire) {
                let mut engine = song
                    .prepare_for_player(
                        Some(&[track.id]),
                        8000,
                        LoopMonitor::default(),
                        character.instruments(),
                    )
                    .unwrap();
                engine.start_at_beat(onset);
                assert!(
                    (0..800).any(|_| engine.next_frame(&mut [0.0; 2]).abs() > 0.0001),
                    "{character} cannot sound {name} track {}",
                    track.id
                );
            }
        }
    }
}

#[test]
fn filtered_hats_are_audible_in_every_arrangement_that_uses_them() {
    use crate::{live_engine::LoopMonitor, looper::LoopNoteEvent};
    for name in ["night_drive", "dammit", "dreidel", "hey_jude"] {
        let mut song = read_song(name);
        let index = song
            .tracks
            .iter()
            .position(|t| {
                !song
                    .instrument(t.instrument_id)
                    .unwrap()
                    .drum_map
                    .is_empty()
            })
            .unwrap();
        let kit = &mut song.tracks[index];
        kit.events.retain(|e| {
            matches!(
                e.event,
                LoopNoteEvent::On { pitch: 42, .. } | LoopNoteEvent::Off { id: 42 }
            )
        });
        let id = kit.id;
        let beat = kit.events[0].position_beats;
        for bird in ["Sparrow", "Oriole"] {
            let character: Character = bird.parse().unwrap();
            let mut engine = song
                .prepare_for_player(
                    Some(&[id]),
                    44_100,
                    LoopMonitor::default(),
                    character.instruments(),
                )
                .unwrap();
            engine.start_at_beat(beat);
            let energy: f64 = (0..1323)
                .map(|_| {
                    let mut frame = [0.0; 2];
                    engine.next_frame(&mut frame);
                    f64::from(frame[0]).powi(2)
                })
                .sum();
            assert!(
                (energy / 1323.0).sqrt() > 0.01,
                "{name} hi-hat too quiet for {bird}"
            );
        }
    }
}

#[test]
fn dreidel_filtered_kits_have_a_bright_attack_on_every_offbeat() {
    use crate::live_engine::LoopMonitor;

    let song = read_song("dreidel");
    let kit = song
        .tracks
        .iter()
        .find(|track| !song.track_instrument(track.id).unwrap().drum_map.is_empty())
        .unwrap();
    let rate = 44_100;
    let samples_per_beat = (60.0 * f64::from(rate) / song.settings.bpm).round() as usize;
    let attack_samples = rate as usize * 30 / 1000;
    for name in ["Sparrow", "Oriole"] {
        let character: Character = name.parse().unwrap();
        let mut engine = song
            .prepare_for_player(
                Some(&[kit.id]),
                rate,
                LoopMonitor::default(),
                character.instruments(),
            )
            .unwrap();
        engine.start_at_beat(0.0);
        let mut frame = [0.0; 2];
        let mut previous = 0.0;
        for beat in 0..song.settings.beats {
            // Sample differences emphasize the hat's hiss even on simultaneous kicks.
            let mut energy = 0.0;
            let offbeat = samples_per_beat / 2;
            for sample in 0..samples_per_beat {
                engine.next_frame(&mut frame);
                let value = f64::from(frame[0]);
                if (offbeat..offbeat + attack_samples).contains(&sample) {
                    energy += (value - previous).powi(2);
                }
                previous = value;
            }
            let rms = (energy / attack_samples as f64).sqrt();
            assert!(
                rms > 0.01,
                "{name} lost the hi-hat at beat {beat}.5 (attack RMS {rms})"
            );
        }
    }
}
