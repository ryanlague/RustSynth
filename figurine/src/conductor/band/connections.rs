//! Manage player connections, failures and session teardown.
use super::{Band, ConnectedPlayer, Membership, Result};
use crate::network::ConductorStream;
use std::io;

impl Band {
    pub(in crate::conductor) fn welcome(
        &mut self,
        stream: ConductorStream,
        character: u8,
        levels: protocol::volume::Levels,
        schedule: protocol::Schedule,
        scheduled: &[u8],
        song: &[u8],
    ) -> Result<&mut ConnectedPlayer> {
        let id = (protocol::LOCAL_PLAYER_ID..=u8::MAX)
            .find(|id| !self.id_in_use(*id, scheduled))
            .ok_or("Player ID limit reached")?;
        let used_names = self
            .names
            .iter()
            .filter(|(id, _)| self.id_in_use(**id, scheduled))
            .map(|(_, name)| *name);
        let mut player =
            ConnectedPlayer::welcome(stream, id, character, levels.player, schedule, used_names)?;
        player.send_song(song)?;
        player.send_volume(levels.band)?;
        self.names.insert(id, player.name);
        log::info!(
            "{} connected; join scheduled ({}).",
            player.name,
            player.schedule_preference
        );
        Ok(self.players.push_mut(player))
    }

    fn id_in_use(&self, id: u8, scheduled: &[u8]) -> bool {
        self.players.iter().any(|player| player.id == id)
            || self.active_ids.contains(&id)
            || scheduled.contains(&id)
    }

    // Membership can change during any request. Keep the survivors and arrange
    // another distribution once the current handoff has finished.
    pub(in crate::conductor) fn contact_players(
        &mut self,
        operation: &str,
        mut request: impl FnMut(&mut ConnectedPlayer) -> io::Result<()>,
    ) -> Result<()> {
        let mut local_error = None;
        let mut lost_player = false;
        self.players.retain_mut(|player| match request(player) {
            Ok(()) => true,
            Err(error) if player.id == protocol::LOCAL_PLAYER_ID => {
                local_error = Some(format!("Local player failed during {operation}: {error}"));
                false
            }
            Err(error) => {
                log::warn!("{} disconnected during {operation}: {error}.", player.name);
                lost_player |= player.membership == Membership::Playing;
                false
            }
        });
        if lost_player {
            self.needs_assignment = true;
            log::info!("Redistribution requested after losing a player.");
        }
        match local_error {
            Some(error) => Err(error.into()),
            None => Ok(()),
        }
    }

    pub(in crate::conductor) fn set_player_volume(
        &mut self,
        id: u8,
        level: protocol::volume::Level,
        band: protocol::volume::BandVolume,
    ) -> Result<()> {
        // Broadcasts tolerate a lost peer. A targeted command must reach its player.
        let mut delivered = false;
        self.contact_players("volume change", |player| {
            if player.id != id || player.leave_requested || player.membership == Membership::Leaving
            {
                return Ok(());
            }
            if player.level != level {
                player.level = level;
                player.send_volume(band)?;
            }
            delivered = true;
            Ok(())
        })?;
        if !delivered {
            return Err(format!("Player {id} is not connected").into());
        }
        Ok(())
    }

    pub(in crate::conductor) fn has_local_player(&self) -> bool {
        self.players
            .iter()
            .any(|p| p.id == protocol::LOCAL_PLAYER_ID)
    }

    pub(in crate::conductor) fn remove_player(&mut self, id: u8) -> Result<()> {
        if id == protocol::LOCAL_PLAYER_ID {
            return Err("The local player must stay. Use end-session to finish.".into());
        }
        let player = self
            .players
            .iter_mut()
            .find(|player| player.id == id)
            .ok_or_else(|| format!("No connected player with ID {id}"))?;
        if !player.request_leave() {
            return Err(format!("{} is already leaving", player.name).into());
        }
        Ok(())
    }

    pub(in crate::conductor) fn end_session(&mut self) -> Result<()> {
        self.finish(false)
    }
    pub(in crate::conductor) fn rediscover(&mut self) -> Result<()> {
        self.finish(true)
    }
    fn finish(&mut self, rediscover: bool) -> Result<()> {
        // Notify everyone before waiting. A silent player cannot delay the others.
        let deadline = std::time::Instant::now() + crate::config::SESSION_END_TIMEOUT;
        let mut missing = Vec::new();
        self.players.retain_mut(|player| {
            if let Err(error) = player.notify_end(
                deadline,
                rediscover && player.id != protocol::LOCAL_PLAYER_ID,
            ) {
                log::warn!("Could not notify {}: {error}", player.name);
                missing.push(player.name.to_string());
                return false;
            }
            true
        });
        for mut player in self.players.drain(..) {
            if let Err(error) = player.confirm_end() {
                log::warn!("Missing end acknowledgement from {}: {error}", player.name);
                missing.push(player.name.to_string());
            }
        }
        if !missing.is_empty() {
            return Err(format!(
                "Session ending without confirmation from {}",
                missing.join(", ")
            )
            .into());
        }
        log::info!("All connected players acknowledged session end.");
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[test]
fn targeted_volume_reports_a_lost_player_and_requests_redistribution() {
    use std::os::unix::net::UnixStream;
    let (peer, stream) = UnixStream::pair().unwrap();
    let mut band = Band::default();
    let mut player = ConnectedPlayer::welcome(
        Box::new(stream),
        2,
        2,
        Default::default(),
        protocol::Schedule::NextNote,
        std::iter::empty(),
    )
    .unwrap();
    player.membership = Membership::Playing;
    band.players.push(player);
    drop(peer);
    assert!(
        band.set_player_volume(
            2,
            protocol::volume::Level::new(10).unwrap(),
            Default::default()
        )
        .is_err()
    );
    assert!(band.players.is_empty());
    assert!(band.needs_assignment);
}
