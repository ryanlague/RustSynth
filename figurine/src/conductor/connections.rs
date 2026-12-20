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

    pub(super) fn accept_pending_connection(&mut self) -> Result<()> {
        if let Some((request, stream)) = self.listener.try_accept()?
            && let Err(error) = self.handle_request(request, stream)
        {
            log::warn!("Connection failed: {error}");
        }
        Ok(())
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
    ) -> Result<()> {
        use protocol::Request;
        let result = match request {
            Request::Join(character, schedule) => {
                return self.welcome_bandmate(stream, character, schedule);
            }
            Request::List(category) => return super::catalog::respond(stream, category),
            Request::Song(name, schedule) => self.queue_song(&name, schedule),
            Request::Transport(action, schedule) => self.handle_action(action, schedule),
        };
        stream.set_deadline(Instant::now() + crate::config::CONTROL_TIMEOUT);
        protocol::reply(&mut stream, result)?;
        Ok(())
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
