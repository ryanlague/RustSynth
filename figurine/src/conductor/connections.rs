use super::{Conductor, Result, connected_player::ConnectedPlayer};
use crate::network::Stream;
use std::{
    io::{self, Read},
    time::{Duration, Instant},
};

impl Conductor {
    pub(super) fn check_connections(&mut self) -> Result<()> {
        if Instant::now() >= self.next_heartbeat {
            self.contact_players("heartbeat", |player| player.read_clock().map(|_| ()))?;
            self.next_heartbeat = Instant::now() + Duration::from_secs(1);
        }
        Ok(())
    }

    pub(super) fn accept_pending_connection(&mut self) -> Result<()> {
        if let Some(stream) = self.listener.try_accept()?
            && let Err(error) = self.accept_connection(stream)
        {
            log::warn!("Connection failed: {error}");
        }
        Ok(())
    }

    pub(super) fn accept_connection(&mut self, mut stream: Stream) -> Result<()> {
        let mut greeting = [0; 6];
        stream.read_exact(&mut greeting)?;
        match &greeting {
            protocol::HELLO => self.welcome_bandmate(stream),
            protocol::catalog::GREETING => super::catalog::respond(stream),
            protocol::song_change::GREETING | protocol::song_change::SCHEDULED_GREETING => {
                let result = protocol::song_change::read_request(&mut stream, &greeting)
                    .map_err(Into::into)
                    .and_then(|(name, schedule)| self.queue_song(&name, schedule));
                protocol::reply(&mut stream, result)?;
                Ok(())
            }
            protocol::transport::GREETING | protocol::transport::SCHEDULED_GREETING => {
                let result = protocol::transport::read_request(&mut stream, &greeting)
                    .map_err(Into::into)
                    .and_then(|(action, schedule)| self.handle_action(action, schedule));
                protocol::reply(&mut stream, result)?;
                Ok(())
            }
            _ => Err("Unknown session greeting or incompatible figurine version".into()),
        }
    }

    fn welcome_bandmate(&mut self, stream: Stream) -> Result<()> {
        let id = (protocol::LOCAL_PLAYER_ID..=u8::MAX)
            .find(|id| !self.id_in_use(*id))
            .ok_or("Player ID limit reached")?;
        let used_names = self
            .names
            .iter()
            .filter(|(id, _)| self.id_in_use(**id))
            .map(|(_, name)| *name);
        let mut player = ConnectedPlayer::welcome(stream, id, used_names)?;
        player.send_song(&self.song.bytes)?;
        self.names.insert(id, player.name);
        log::info!(
            "{} connected; join scheduled ({}).",
            player.name,
            player.schedule_preference
        );
        self.players.push(player);
        Ok(())
    }

    fn id_in_use(&self, id: u8) -> bool {
        self.players.iter().any(|player| player.id == id)
            || self.active_ids.contains(&id)
            || self
                .scheduled_handoff
                .as_ref()
                .is_some_and(|handoff| handoff.player_ids.contains(&id))
    }

    // Membership can change during any request. Keep the survivors and arrange
    // another distribution once the current handoff has finished.
    pub(super) fn contact_players(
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
                lost_player |= player.membership == super::Membership::Playing;
                false
            }
        });
        if lost_player {
            self.needs_assignment = true;
            if self.playback.is_running() {
                log::info!(
                    "Redistribution requested ({}).",
                    protocol::Schedule::DEFAULT_MEMBERSHIP
                );
            }
        }
        match local_error {
            Some(error) => Err(error.into()),
            None => Ok(()),
        }
    }

    pub(super) fn report_membership(&mut self, present: Vec<u8>) {
        for id in present.iter().filter(|id| !self.active_ids.contains(id)) {
            log::info!("{} joined playback.", self.names[id]);
        }
        for id in self.active_ids.iter().filter(|id| !present.contains(id)) {
            log::info!("{} left playback; parts reassigned.", self.names[id]);
        }
        self.active_ids = present;
    }
}
