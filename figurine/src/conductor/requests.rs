//! Accept player handshakes and dispatch incoming controller requests.
use super::{Conductor, Result};
use crate::network::ConductorStream;
use std::time::Instant;

impl Conductor {
    pub(super) fn check_connections(&mut self) -> Result<()> {
        let now = Instant::now();
        let due = now >= self.next_heartbeat;
        if due {
            self.next_heartbeat = now + crate::config::HEARTBEAT_INTERVAL;
        }
        self.band
            .contact_players("heartbeat", |player| player.heartbeat(due))
    }

    pub(super) fn accept_pending_connection(&mut self) -> Result<Option<ConductorStream>> {
        let Some((request, stream)) = self.listener.try_accept()? else {
            return Ok(None);
        };
        match self.handle_request(request, stream) {
            Ok(shutdown) => Ok(shutdown),
            Err(error) => {
                log::warn!("Connection failed: {error}");
                Ok(None)
            }
        }
    }

    pub(super) fn accept_connection(&mut self, mut stream: ConductorStream) -> Result<()> {
        let protocol::Request::Join(character, schedule) = protocol::Request::read(&mut stream)?
        else {
            return Err("Expected a player handshake".into());
        };
        self.welcome_bandmate(stream, character, schedule)
    }

    fn handle_request(
        &mut self,
        request: protocol::Request,
        mut stream: ConductorStream,
    ) -> Result<Option<ConductorStream>> {
        use protocol::Request;
        let result = match request {
            Request::Join(character, schedule) => {
                self.welcome_bandmate(stream, character, schedule)?;
                return Ok(None);
            }
            Request::List(category) => {
                super::catalog::respond(stream, category, self.owner())?;
                return Ok(None);
            }
            Request::EndSession => return Ok(Some(stream)),
            Request::Status => {
                protocol::reply_text(&mut stream, &self.status())?;
                return Ok(None);
            }
            Request::RemovePlayer(id) => self.band.remove_player(id),
            Request::Song(name, schedule) => {
                self.queue_song(&name, schedule, std::time::Duration::ZERO)
            }
            Request::Transport(action, schedule) => self.handle_action(action, schedule),
        };
        stream.set_deadline(Instant::now() + crate::config::CONTROL_TIMEOUT);
        protocol::reply(&mut stream, result)?;
        Ok(None)
    }

    fn welcome_bandmate(
        &mut self,
        stream: ConductorStream,
        character: u8,
        schedule: protocol::Schedule,
    ) -> Result<()> {
        let scheduled = self
            .scheduled_handoff
            .as_ref()
            .map_or(&[][..], |h| h.player_ids.as_slice());
        self.band
            .welcome(stream, character, schedule, scheduled, &self.song.bytes)
    }
}
