use rust_synth_engine::instrument_type::{Family, InstrumentType};

#[derive(Clone, Copy)]
pub(crate) struct Track {
    pub id: u8,
    pub kind: InstrumentType,
}

pub(crate) struct Assignment {
    pub player_id: u8,
    pub track_ids: Vec<u8>,
}

impl Assignment {
    pub fn distribute(tracks: &[Track], players: &[(u8, Family)]) -> Result<Vec<Self>, String> {
        if tracks.is_empty() || players.is_empty() {
            return Err("A session needs at least one track and one player".into());
        }
        let mut rng = fastrand::Rng::new();
        let mut parts: Vec<_> = players
            .iter()
            .map(|(id, _)| Self {
                player_id: *id,
                track_ids: Vec::new(),
            })
            .collect();
        let mut families = Vec::new();
        let mut available = vec![true; players.len()];
        for family in Family::ALL {
            let tracks: Vec<_> = tracks
                .iter()
                .copied()
                .filter(|t| t.kind.family == family)
                .collect();
            if tracks.is_empty() {
                continue;
            }
            let mut members: Vec<_> = (0..players.len())
                .filter(|&i| players[i].1 == family)
                .collect();
            rng.shuffle(&mut members);
            members.truncate(tracks.len());
            for &i in &members {
                available[i] = false;
            }
            families.push(FamilyGroup {
                requested: !members.is_empty(),
                tracks,
                members,
            });
        }

        // Give each available player a whole unclaimed family first. Once every
        // family has an owner, share unclaimed families before requested ones.
        let mut spare = Vec::new();
        for (player, free) in available.into_iter().enumerate() {
            if !free {
                continue;
            }
            let group = families
                .iter_mut()
                .filter(|g| g.members.len() < g.tracks.len())
                .max_by_key(|g| {
                    (
                        g.members.is_empty(),
                        !g.requested,
                        g.tracks.len().div_ceil(g.members.len().max(1)),
                    )
                });
            if let Some(group) = group {
                group.members.push(player);
            } else {
                spare.push(player);
            }
        }

        // Allocate owned families before placing any leftover whole families.
        families.sort_by_key(|g| (g.members.is_empty(), std::cmp::Reverse(g.tracks.len())));
        for group in families {
            if group.members.is_empty() {
                let player = (0..players.len())
                    .min_by_key(|&i| parts[i].track_ids.len())
                    .unwrap();
                parts[player]
                    .track_ids
                    .extend(group.tracks.iter().map(|t| t.id));
            } else {
                assign_family(group.tracks, &group.members, &mut parts, &mut rng);
            }
        }
        for i in spare {
            let preferred = tracks.iter().filter(|t| t.kind.family == players[i].1);
            let track = rng
                .choose_multiple(preferred, 1)
                .first()
                .copied()
                .or_else(|| rng.choice(tracks))
                .unwrap();
            parts[i].track_ids.push(track.id);
        }
        Ok(parts)
    }
}

struct FamilyGroup {
    tracks: Vec<Track>,
    members: Vec<usize>,
    requested: bool,
}

/// Allocate players to sibling branches before subdividing any one branch.
fn assign_family(
    mut tracks: Vec<Track>,
    members: &[usize],
    parts: &mut [Assignment],
    rng: &mut fastrand::Rng,
) {
    let Some(first) = tracks.first() else {
        return;
    };
    if members.len() == 1 {
        parts[members[0]]
            .track_ids
            .extend(tracks.iter().map(|t| t.id));
        return;
    }
    let depth = (0..InstrumentType::MAX_DEPTH - 1).find(|&depth| {
        let branch = first.kind.branches().get(depth);
        tracks[1..]
            .iter()
            .any(|t| t.kind.branches().get(depth) != branch)
    });
    let Some(depth) = depth else {
        // Every track here has the same complete type.
        rng.shuffle(&mut tracks);
        for (track, &player) in tracks.iter().zip(members.iter().cycle()) {
            parts[player].track_ids.push(track.id);
        }
        return;
    };

    tracks.sort_by_key(|t| t.kind.branches().get(depth));
    let mut branches: Vec<_> = tracks
        .chunk_by(|a, b| a.kind.branches().get(depth) == b.kind.branches().get(depth))
        .collect();
    if branches.len() >= members.len() {
        // Give whole branches to the least-loaded players, largest branches first.
        branches.sort_by_key(|branch| std::cmp::Reverse(branch.len()));
        for branch in branches {
            let player = *members
                .iter()
                .min_by_key(|&&i| parts[i].track_ids.len())
                .unwrap();
            parts[player].track_ids.extend(branch.iter().map(|t| t.id));
        }
        return;
    }

    let seats = players_per_branch(&branches, members.len());
    let mut remaining = members;
    for (branch, count) in branches.into_iter().zip(seats) {
        let (players, rest) = remaining.split_at(count);
        assign_family(branch.to_vec(), players, parts, rng);
        remaining = rest;
    }
}

/// Reserve one player per branch, then give extra players to busier branches.
fn players_per_branch(branches: &[&[Track]], player_count: usize) -> Vec<usize> {
    let mut seats = vec![1; branches.len()];
    for _ in branches.len()..player_count {
        let largest = (0..branches.len())
            .filter(|&i| seats[i] < branches[i].len())
            .max_by_key(|&i| branches[i].len().div_ceil(seats[i]));
        let Some(index) = largest else {
            break;
        };
        seats[index] += 1;
    }
    seats
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_synth_engine::presets::InstrumentKind::{self, *};

    fn distribute(kinds: &[InstrumentKind], requests: &[Family]) -> Vec<Vec<u8>> {
        let tracks: Vec<_> = kinds
            .iter()
            .enumerate()
            .map(|(i, k)| Track {
                id: i as u8 + 1,
                kind: k.instrument_type(),
            })
            .collect();
        let players: Vec<_> = requests
            .iter()
            .enumerate()
            .map(|(i, p)| (i as u8 + 1, *p))
            .collect();
        let parts = Assignment::distribute(&tracks, &players).unwrap();
        let mut all = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            assert_eq!(part.player_id, players[i].0);
            assert!(!part.track_ids.is_empty());
            all.extend_from_slice(&part.track_ids);
        }
        assert_eq!(all.len(), tracks.len().max(players.len()));
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), tracks.len());
        parts
            .into_iter()
            .map(|mut p| {
                p.track_ids.sort_unstable();
                p.track_ids
            })
            .collect()
    }

    #[test]
    fn unclaimed_families_fill_unassigned_players_then_go_to_the_lightest_part() {
        let parts = distribute(
            &[LeadVoice, HarmonyVoice, Guitar, Keys],
            &[Family::Voices, Family::Percussion],
        );
        assert_eq!(parts, [vec![1, 2], vec![3, 4]]);

        let mut parts = distribute(&[Kick, Snare, LeadVoice], &[Family::Keys, Family::Strings]);
        parts.sort();
        assert_eq!(parts, [vec![1, 2], vec![3]]);
    }

    #[test]
    fn keeps_drumset_together_before_splitting_kick_and_snare() {
        let drums = Family::Percussion;
        let mut parts = distribute(&[Kick, Snare, NoiseTom, HiHat], &[drums, drums]);
        parts.sort();
        assert_eq!(parts, [vec![1, 2, 4], vec![3]]);
        let mut parts = distribute(&[Kick, Snare, Snare], &[drums, drums]);
        parts.sort();
        assert_eq!(parts, [vec![1], vec![2, 3]]);
    }

    #[test]
    fn identical_parts_share_evenly_and_surplus_players_double_preferred_tracks() {
        let voice = Family::Voices;
        let parts = distribute(&[LeadVoice; 9], &[voice; 3]);
        assert!(parts.iter().all(|p| p.len() == 3));
        let parts = distribute(
            &[Snare, LeadVoice],
            &[voice, voice, Family::Percussion, voice],
        );
        assert_eq!(parts, [vec![2], vec![2], vec![1], vec![2]]);
    }

    #[test]
    fn splits_at_the_last_supported_level() {
        let mut tracks = vec![];
        for (i, leaf) in [
            &["a", "b", "c", "d", "e", "f", "one"],
            &["a", "b", "c", "d", "e", "f", "two"],
            &["a", "b", "c", "d", "e", "f", "two"],
        ]
        .into_iter()
        .enumerate()
        {
            tracks.push(Track {
                id: i as u8,
                kind: InstrumentType::new(Family::Percussion, leaf),
            });
        }
        let parts =
            Assignment::distribute(&tracks, &[(1, Family::Percussion), (2, Family::Percussion)])
                .unwrap();
        assert!(parts.iter().any(|p| p.track_ids == [1, 2]));
    }

    #[test]
    fn rejects_impossible_sessions() {
        assert!(Assignment::distribute(&[], &[(1, Family::Voices)]).is_err());
        assert!(
            Assignment::distribute(
                &[Track {
                    id: 1,
                    kind: Kick.instrument_type()
                }],
                &[]
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod piano_tests {
    use super::*;
    use crate::character::Character;
    use rust_synth_engine::{song::Song, waveform::Waveform};

    #[test]
    fn four_or_five_linnets_cover_every_piano_part_once() {
        for project in ["fur_elise", "bwv_847"] {
            let path = format!(
                "{}/../data/projects/{project}.rustsynth.json",
                env!("CARGO_MANIFEST_DIR")
            );
            let song = Song::read(&path).unwrap();
            check_piano_parts(&song);
        }
    }

    fn check_piano_parts(song: &Song) {
        let linnet: Character = "Linnet".parse().unwrap();
        assert_eq!(linnet.wire_id(), 9);
        assert_eq!(linnet.preferred_family(), Family::Keys);
        let tracks: Vec<_> = song
            .tracks
            .iter()
            .map(|track| {
                let instrument = song.track_instrument(track.id).unwrap();
                let role = track.resolved_role(instrument.kind);
                let sound = linnet.instruments().sound(instrument.kind, role);
                assert_eq!(sound.waveform, Waveform::Piano);
                assert_eq!(sound.octave_shift, 0);
                assert!(!track.events.is_empty());
                Track {
                    id: track.id,
                    kind: instrument.instrument_type(),
                }
            })
            .collect();
        for count in [4, 5] {
            let players: Vec<_> = (1..=count)
                .map(|id| (id, linnet.preferred_family()))
                .collect();
            let parts = Assignment::distribute(&tracks, &players).unwrap();
            assert_eq!(parts.len(), count as usize);
            assert!(parts.iter().all(|p| !p.track_ids.is_empty()));
            let mut ids: Vec<_> = parts.into_iter().flat_map(|p| p.track_ids).collect();
            ids.sort_unstable();
            assert_eq!(ids, [1, 2, 3, 4, 5]);
        }
    }
}
