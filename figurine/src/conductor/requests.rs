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
        let protocol::Request::Join(character, schedule, level, song_format) =
            protocol::Request::read(&mut stream)?
        else {
            return Err("Expected a player handshake".into());
        };
        self.welcome_bandmate(stream, character, schedule, level, song_format)
    }

    fn handle_request(
        &mut self,
        request: protocol::Request,
        mut stream: ConductorStream,
    ) -> Result<Option<ConductorStream>> {
        use protocol::Request;
        let result = match request {
            Request::Join(character, schedule, level, song_format) => {
                self.welcome_bandmate(stream, character, schedule, level, song_format)?;
                return Ok(None);
            }
            Request::List(category) => {
                super::catalog::respond(stream, category, self.owner())?;
                return Ok(None);
            }
            Request::EndSession => return Ok(Some(stream)),
            Request::Version(all) => {
                let text = self.versions(all);
                protocol::reply_text(&mut stream, &text)?;
                return Ok(None);
            }
            Request::Status => {
                protocol::reply_text(&mut stream, &self.status())?;
                return Ok(None);
            }
            Request::Volume(change) => self.set_volume(change),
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

    fn set_volume(&mut self, change: protocol::volume::Change) -> Result<()> {
        use protocol::volume::Change;
        let previous = self.volume;
        match change {
            Change::Master(level) => self.volume.master = level,
            Change::Limit(level) => self.volume.limit = level,
            Change::Player(id, level) => {
                return self.band.set_player_volume(id, level, self.volume);
            }
        }
        if previous == self.volume {
            return Ok(());
        }
        self.band
            .contact_players("volume change", |p| p.send_volume(self.volume))
    }

    fn welcome_bandmate(
        &mut self,
        stream: ConductorStream,
        character: u8,
        schedule: protocol::Schedule,
        level: protocol::volume::Level,
        song_format: Option<u32>,
    ) -> Result<()> {
        if song_format.is_none()
            && (self.song.score.has_recordings()
                || self
                    .next_song
                    .as_ref()
                    .is_some_and(|n| n.song.score.has_recordings()))
        {
            return Err("A player with recorded audio support is required".into());
        }
        if let Some(format) = song_format
            && format != engine::config::SONG_FILE_VERSION
        {
            return Err(format!("Character {character} needs a compatible update (song format {format}, expected {})",engine::config::SONG_FILE_VERSION).into());
        }
        let scheduled = self
            .scheduled_handoff
            .as_ref()
            .map_or(&[][..], |h| h.player_ids.as_slice());
        let player = self.band.welcome(
            stream,
            character,
            protocol::volume::Levels {
                band: self.volume,
                player: level,
            },
            schedule,
            scheduled,
            &self.song.bytes,
        )?;
        player.extended = song_format.is_some();
        Ok(())
    }
}
