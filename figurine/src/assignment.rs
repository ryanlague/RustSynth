#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Assignment {
    pub(crate) player_id: u8,
    pub(crate) track_ids: Vec<u8>,
}

impl Assignment {
    pub(crate) fn distribute(track_ids: &[u8], player_ids: &[u8]) -> Result<Vec<Self>, String> {
        if player_ids.is_empty() {
            return Err("At least one player is required".into());
        }

        let mut assignments = Vec::new();
        for &player_id in player_ids {
            assignments.push(Self {
                player_id,
                track_ids: Vec::new(),
            });
        }

        for (index, &track_id) in track_ids.iter().enumerate() {
            let player_index = index % assignments.len();
            assignments[player_index].track_ids.push(track_id);
        }

        Ok(assignments)
    }
}

#[cfg(test)]
mod tests {
    use super::Assignment;

    #[test]
    fn distributes_tracks_in_turn() {
        assert_eq!(
            Assignment::distribute(&[3, 7, 9], &[20, 10]).unwrap(),
            vec![
                Assignment {
                    player_id: 20,
                    track_ids: vec![3, 9]
                },
                Assignment {
                    player_id: 10,
                    track_ids: vec![7]
                },
            ]
        );
    }

    #[test]
    fn one_player_gets_the_whole_song_in_order() {
        let assignments = Assignment::distribute(&[9, 2, 5], &[42]).unwrap();
        assert_eq!(
            assignments,
            [Assignment {
                player_id: 42,
                track_ids: vec![9, 2, 5]
            }]
        );
    }

    #[test]
    fn extra_players_receive_empty_parts() {
        let assignments = Assignment::distribute(&[5], &[8, 3]).unwrap();
        assert_eq!(
            assignments,
            [
                Assignment {
                    player_id: 8,
                    track_ids: vec![5]
                },
                Assignment {
                    player_id: 3,
                    track_ids: vec![]
                },
            ]
        );
    }

    #[test]
    fn an_empty_song_gives_each_player_an_empty_part() {
        let assignments = Assignment::distribute(&[], &[2, 4]).unwrap();
        assert_eq!(
            assignments,
            [
                Assignment {
                    player_id: 2,
                    track_ids: vec![]
                },
                Assignment {
                    player_id: 4,
                    track_ids: vec![]
                },
            ]
        );
    }

    #[test]
    fn rejects_an_empty_player_list() {
        assert_eq!(
            Assignment::distribute(&[3], &[]).unwrap_err(),
            "At least one player is required"
        );
    }
}
