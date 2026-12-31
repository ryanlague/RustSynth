//! Distribute song tracks across players using their preferred instrument families.
use crate::{
    instrument_type::{Family, InstrumentType, TrackRole},
    song::Song,
};

#[derive(Clone, Copy)]
pub struct AssignmentTrack {
    pub id: u8,
    pub kind: InstrumentType,
    pub priority: u8,
    pub role: TrackRole,
}

impl AssignmentTrack {
    /// Song order breaks ties between playable leads.
    fn primary_lead(tracks: &[Self]) -> Option<u8> {
        tracks
            .iter()
            .filter(|t| t.role == TrackRole::Lead)
            .min_by_key(|t| std::cmp::Reverse(t.priority))
            .map(|t| t.id)
    }

    pub fn from_song(song: &Song) -> Result<Vec<Self>, &'static str> {
        song.playable_tracks()
            .map(|track| {
                let slot = song
                    .instrument(track.instrument_id)
                    .ok_or("Track references an unknown instrument")?;
                Ok(Self {
                    id: track.id,
                    kind: slot.instrument_type(),
                    role: track.resolved_role(slot.kind),
                    priority: track.assignment_priority,
                })
            })
            .collect()
    }
}

pub struct Assignment {
    pub player_id: u8,
    pub track_ids: Vec<u8>,
}

impl Assignment {
    /// Keep the normal family allocation and workload, trading just one part if needed.
    pub fn distribute_with_lead(
        tracks: &[AssignmentTrack],
        players: &[(u8, Family)],
        lead_player: Option<u8>,
    ) -> Result<Vec<Self>, String> {
        let mut parts = Self::distribute(tracks, players)?;
        // The owner may have disconnected while preparing a handoff.
        let Some(target) = lead_player.and_then(|id| parts.iter().position(|p| p.player_id == id))
        else {
            return Ok(parts);
        };
        let Some(lead) = AssignmentTrack::primary_lead(tracks) else {
            return Ok(parts);
        };
        if parts[target].track_ids.contains(&lead) {
            return Ok(parts);
        }
        let source = parts
            .iter()
            .position(|p| p.track_ids.contains(&lead))
            .ok_or("Primary lead was not assigned")?;
        // Trade a featured part to keep the main lines spread out.
        let trade = tracks
            .iter()
            .filter(|t| parts[target].track_ids.contains(&t.id))
            .max_by_key(|t| (t.priority, t.kind.family == players[source].1))
            .ok_or("Conductor has no assigned tracks")?;
        parts[source].replace_track(lead, trade.id);
        parts[target].replace_track(trade.id, lead);
        Ok(parts)
    }

    fn replace_track(&mut self, old: u8, new: u8) {
        let slot = self
            .track_ids
            .iter_mut()
            .find(|id| **id == old)
            .expect("assigned track");
        *slot = new;
    }

    pub fn distribute(
        tracks: &[AssignmentTrack],
        players: &[(u8, Family)],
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
        if players.len() < tracks.len() {
            spread_featured_parts(tracks, players, &mut parts);
        }
        // Every track already has one player. Balance further copies within
        // each spare player's preferred family, breaking equal counts randomly.
        let mut copies = [0u8; u8::MAX as usize + 1];
        for i in spare {
            let track = tracks
                .iter()
                .map(|t| (t, rng.u32(..)))
                .min_by_key(|(t, tie)| {
                    (
                        t.kind.family != players[i].1,
                        copies[usize::from(t.id)],
                        *tie,
                    )
                })
                .map(|(t, _)| t)
                .expect("nonempty session");
            copies[usize::from(track.id)] += 1;
            parts[i].track_ids.push(track.id);
        }
        Ok(parts)
    }
}

/// Keep the family allocation unless two featured lines landed on one player.
/// Reserve one owner for each of the highest-ranked parts before moving any.
fn spread_featured_parts(
    tracks: &[AssignmentTrack],
    players: &[(u8, Family)],
    parts: &mut [Assignment],
) {
    let mut featured: Vec<_> = tracks.iter().filter(|t| t.priority > 0).collect();
    if featured.len() < 2 || parts.len() < 2 {
        return;
    }
    featured.sort_by_key(|t| std::cmp::Reverse(t.priority));
    featured.truncate(parts.len());
    // When two lines share an owner, keep their preferred family with them.
    featured.sort_by_key(|track| {
        !parts.iter().zip(players).any(|(part, &(_, family))| {
            family == track.kind.family && part.track_ids.contains(&track.id)
        })
    });
    let mut occupied = vec![false; parts.len()];
    let mut shared = Vec::new();
    for track in featured {
        let owner = parts
            .iter()
            .position(|p| p.track_ids.contains(&track.id))
            .expect("every track is assigned");
        if occupied[owner] {
            shared.push((owner, track));
        }
        occupied[owner] = true;
    }
    for (owner, track) in shared {
        let target = (0..parts.len())
            .filter(|&i| !occupied[i])
            .min_by_key(|&i| (players[i].1 != track.kind.family, parts[i].track_ids.len()))
            .expect("at most one featured part per player");
        occupied[target] = true;
        // Where possible trade a supporting part to keep the load balanced.
        if parts[target].track_ids.len() >= parts[owner].track_ids.len() {
            let preferred = players[target].1;
            let supporting = tracks
                .iter()
                .filter(|t| parts[target].track_ids.contains(&t.id));
            let keep_preferred = track.kind.family != preferred
                && supporting
                    .clone()
                    .filter(|t| t.kind.family == preferred)
                    .count()
                    == 1;
            let swap = supporting
                .filter(|t| !keep_preferred || t.kind.family != preferred)
                .min_by_key(|t| (t.priority, t.kind.family != players[owner].1));
            if let Some(other) = swap {
                parts[target].track_ids.retain(|&id| id != other.id);
                parts[owner].track_ids.push(other.id);
            }
        }
        parts[owner].track_ids.retain(|&id| id != track.id);
        parts[target].track_ids.push(track.id);
    }
}

struct FamilyGroup {
    tracks: Vec<AssignmentTrack>,
    members: Vec<usize>,
    requested: bool,
}

/// Allocate players to sibling branches before subdividing any one branch.
fn assign_family(
    mut tracks: Vec<AssignmentTrack>,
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
        // Deal priority parts first. The stable sort keeps ties randomized.
        rng.shuffle(&mut tracks);
        tracks.sort_by_key(|track| std::cmp::Reverse(track.priority));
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
fn players_per_branch(branches: &[&[AssignmentTrack]], player_count: usize) -> Vec<usize> {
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
    use crate::presets::InstrumentKind::{self, *};

    fn distribute(kinds: &[InstrumentKind], requests: &[Family]) -> Vec<Vec<u8>> {
        let tracks: Vec<_> = kinds
            .iter()
            .enumerate()
            .map(|(i, k)| AssignmentTrack {
                id: i as u8 + 1,
                kind: k.instrument_type(),
                role: TrackRole::for_instrument(*k),
                priority: 0,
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
    fn doubling_balances_copies_within_the_eligible_family() {
        for preference in [Family::Voices, Family::Keys] {
            let parts = distribute(&[LeadVoice, HarmonyVoice, Snare], &[preference; 9]);
            let count = |id| parts.iter().filter(|part| part.contains(&id)).count();
            if preference == Family::Voices {
                assert_eq!([count(1), count(2), count(3)], [4, 4, 1]);
            } else {
                assert_eq!([count(1), count(2), count(3)], [3, 3, 3]);
            }
        }
    }

    #[test]
    fn featured_lines_spread_without_taking_away_a_requested_family() {
        let tracks =
            [(1, LeadVoice, 3), (2, Guitar, 2), (3, Kick, 0)].map(|(id, kind, priority)| {
                AssignmentTrack {
                    id,
                    kind: kind.instrument_type(),
                    role: TrackRole::for_instrument(kind),
                    priority,
                }
            });
        let players = [(1, Family::Strings), (2, Family::Percussion)];
        let parts = Assignment::distribute(&tracks, &players).unwrap();
        assert!(parts[0].track_ids.contains(&2));
        assert!(parts[1].track_ids.contains(&3));
        assert!(parts[1].track_ids.contains(&1));
    }

    #[test]
    fn identical_instruments_deal_highest_priority_first_regardless_of_track_order() {
        let tracks = [(1, 0), (2, 10), (3, 30), (4, 20)].map(|(id, priority)| AssignmentTrack {
            id,
            priority,
            kind: Guitar.instrument_type(),
            role: TrackRole::Chordal,
        });
        let players = [(1, Family::Strings), (2, Family::Strings)];
        let parts = Assignment::distribute(&tracks, &players).unwrap();
        let mut deals: Vec<_> = parts.into_iter().map(|part| part.track_ids).collect();
        deals.sort();
        assert_eq!(deals, [vec![3, 2], vec![4, 1]]);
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
            tracks.push(AssignmentTrack {
                id: i as u8,
                kind: InstrumentType::new(Family::Percussion, leaf),
                role: TrackRole::Percussion,
                priority: 0,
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
                &[AssignmentTrack {
                    id: 1,
                    priority: 0,
                    role: TrackRole::Percussion,
                    kind: Kick.instrument_type()
                }],
                &[]
            )
            .is_err()
        );
    }
}
