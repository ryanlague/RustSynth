//! Distribute tracks and prepare each player's part before a handoff.
use super::{Band, Membership, Result, SessionSong};
use engine::assignment::{self, Assignment};

impl Band {
    pub(in crate::conductor) fn prepare_current_parts(&mut self, song: &SessionSong) -> Result<()> {
        if !self.needs_assignment {
            self.contact_players("playback preparation", |player| {
                if player.membership == Membership::Playing {
                    player.prepare_tracks()?;
                }
                Ok(())
            })?;
        }
        if self.needs_assignment {
            self.reassign_tracks(song)?;
        }
        Ok(())
    }

    pub(in crate::conductor) fn reassign_tracks(&mut self, song: &SessionSong) -> Result<()> {
        // Sending a part can reveal a lost player. Retry with the survivors.
        loop {
            self.needs_assignment = false;
            self.prepare_assignments(song)?;
            if !self.needs_assignment {
                return Ok(());
            }
        }
    }

    fn prepare_assignments(&mut self, song: &SessionSong) -> Result<()> {
        let requests: Vec<_> = self
            .players
            .iter()
            .filter(|player| player.membership == Membership::Playing)
            .map(|player| (player.id, player.name.character.preferred_family()))
            .collect();
        let parts = Assignment::distribute_with_lead(&song.tracks, &requests, song.lead_player)?;
        log::info!("Preparing track assignments.");
        log::info!(
            "\n{}",
            assignment::format_table(&song.score, &parts, |id| self.names[&id])
        );
        self.send_assignments(parts)
    }

    fn send_assignments(&mut self, mut parts: Vec<Assignment>) -> Result<()> {
        // Validate the complete lineup before sending anything. Each ID must occur once.
        let mut playing = self
            .players
            .iter()
            .filter(|p| p.membership == Membership::Playing);
        if parts.len() != playing.clone().count()
            || !playing.all(|player| parts.iter().any(|part| part.player_id == player.id))
        {
            return Err("Assignments do not match the current players".into());
        }
        self.contact_players("assignment", |player| {
            if let Some(index) = parts.iter().position(|part| part.player_id == player.id) {
                player.assign_tracks(parts.swap_remove(index).track_ids)?;
            }
            Ok(())
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use protocol::Schedule;
    use std::os::unix::net::UnixStream;

    #[test]
    fn assignments_follow_ids_even_when_delivered_in_reverse_order() {
        let mut band = Band::default();
        let mut workers = Vec::new();
        for id in [1, 2] {
            let (mut client, server) = UnixStream::pair().unwrap();
            workers.push(std::thread::spawn(move || {
                let (assigned, _) =
                    protocol::handshake(&mut client, 2, Schedule::NextNote).unwrap();
                assert_eq!(assigned, id);
                protocol::receive_song(&mut client, 16).unwrap();
                assert!(matches!(protocol::Command::read(&mut client).unwrap(),protocol::Command::Volume(levels) if levels==Default::default()));
                let protocol::Command::AssignTracks(tracks) =
                    protocol::Command::read(&mut client).unwrap()
                else {
                    panic!("expected assignment")
                };
                protocol::send_ready(&mut client).unwrap();
                (id, tracks)
            }));
            let mut server: crate::network::ConductorStream = Box::new(server);
            let protocol::Request::Join(character, schedule, level, _) =
                protocol::Request::read(&mut server).unwrap()
            else {
                panic!("expected join")
            };
            band.welcome(
                server,
                character,
                protocol::volume::Levels {
                    player: level,
                    ..Default::default()
                },
                schedule,
                &[],
                b"{}",
            )
            .unwrap();
            band.players.last_mut().unwrap().membership = Membership::Playing;
        }

        let part = |player_id| Assignment {
            player_id,
            track_ids: vec![10 * player_id],
        };
        assert!(band.send_assignments(vec![part(1), part(1)]).is_err());
        band.send_assignments(vec![part(2), part(1)]).unwrap();
        for worker in workers {
            let (id, tracks) = worker.join().unwrap();
            assert_eq!(tracks, [10 * id]);
        }
    }
}
