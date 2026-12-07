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
    pub fn distribute(
        tracks: &[Track],
        players: &[(u8, Option<Family>)],
    ) -> Result<Vec<Self>, String> {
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
                .filter(|&i| players[i].1 == Some(family))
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
                    .min_by_key(|&i| (players[i].1.is_some(), parts[i].track_ids.len()))
                    .unwrap();
                parts[player]
                    .track_ids
                    .extend(group.tracks.iter().map(|t| t.id));
            } else {
                assign_family(group.tracks, &group.members, &mut parts, &mut rng);
            }
        }
        for i in spare {
            let preferred = tracks
                .iter()
                .filter(|t| Some(t.kind.family) == players[i].1);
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

    fn distribute(kinds: &[InstrumentKind], requests: &[Option<Family>]) -> Vec<Vec<u8>> {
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
    fn keeps_drumset_together_before_splitting_kick_and_snare() {
        let drums = Some(Family::Percussion);
        let mut parts = distribute(&[Kick, Snare, NoiseTom, HiHat], &[drums, drums]);
        parts.sort();
        assert_eq!(parts, [vec![1, 2, 4], vec![3]]);
        let mut parts = distribute(&[Kick, Snare, Snare], &[drums, drums]);
        parts.sort();
        assert_eq!(parts, [vec![1], vec![2, 3]]);
    }

    #[test]
    fn identical_parts_share_evenly_and_surplus_players_double_preferred_tracks() {
        let voice = Some(Family::Voices);
        let parts = distribute(&[LeadVoice; 9], &[voice; 3]);
        assert!(parts.iter().all(|p| p.len() == 3));
        let parts = distribute(
            &[Snare, LeadVoice],
            &[voice, voice, Some(Family::Percussion), voice],
        );
        assert_eq!(parts, [vec![2], vec![2], vec![1], vec![2]]);
    }

    #[test]
    fn fallback_covers_unrequested_tracks_and_players() {
        let parts = distribute(
            &[LeadVoice, HarmonyVoice, Kick, Guitar],
            &[None, Some(Family::Voices)],
        );
        assert_eq!(parts, [vec![3, 4], vec![1, 2]]);
        distribute(
            &[LeadVoice, HarmonyVoice, OohVoice],
            &[Some(Family::Voices), Some(Family::Keys), None],
        );
        distribute(&[LeadVoice], &[None; 5]);
        distribute(&[Kick, Snare, LeadVoice], &[None]);
    }

    #[test]
    fn automatic_players_keep_whole_families_then_split_subcategories() {
        let song = [LeadVoice, Kick, HarmonyVoice, NoiseTom, Snare];
        let mut two = distribute(&song, &[None; 2]);
        two.sort();
        assert_eq!(two, [vec![1, 3], vec![2, 4, 5]]);
        let mut three = distribute(&song, &[None; 3]);
        three.sort();
        assert_eq!(three, [vec![1, 3], vec![2, 5], vec![4]]);
    }

    #[test]
    fn automatic_players_share_an_unclaimed_family_before_touching_a_requested_one() {
        let song = [LeadVoice, HarmonyVoice, OohVoice, Kick, NoiseTom];
        let parts = distribute(&song, &[None, None, Some(Family::Voices)]);
        assert_eq!(parts[2], [1, 2, 3]);
        assert_eq!(parts[0].len(), 1);
        assert_eq!(parts[1].len(), 1);
        let parts = distribute(
            &[LeadVoice, HarmonyVoice, HarmonyVoice],
            &[Some(Family::Voices), None],
        );
        assert!(parts.contains(&vec![2, 3]));
        assert!(parts.contains(&vec![1]));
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
        let parts = Assignment::distribute(
            &tracks,
            &[(1, Some(Family::Percussion)), (2, Some(Family::Percussion))],
        )
        .unwrap();
        assert!(parts.iter().any(|p| p.track_ids == [1, 2]));
    }

    #[test]
    fn rejects_impossible_sessions() {
        assert!(Assignment::distribute(&[], &[(1, None)]).is_err());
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
