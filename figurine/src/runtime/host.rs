//! Run the conductor and its local player on separate threads.
use super::{Figurine, Result};
use crate::{conductor::Conductor, config::DEFAULT_TEMPO_PERCENT, player::PlayerSession};
use std::thread;

impl Figurine {
    pub(super) fn host(&mut self, song: &str) -> Result<()> {
        if self.shutdown.requested() {
            return Ok(());
        }
        self.network_provider.init_network()?;
        if self.shutdown.requested() {
            return Ok(());
        }
        let endpoint = self.connector.listen_for_connections()?;
        self.serve(endpoint, song, DEFAULT_TEMPO_PERCENT, || true)
    }

    pub(super) fn serve(
        &mut self,
        endpoint: crate::network::ConductorEndpoint,
        song: &str,
        tempo: u8,
        mut advertise: impl FnMut() -> bool,
    ) -> Result<()> {
        let mut conductor = Conductor::new(
            endpoint.listener,
            song,
            tempo,
            self.network_provider.name(),
            (!self.unrestricted).then_some(self.character),
        )?;
        conductor.volume = self.devices.volume.levels().band;
        conductor.observer = self.devices.observer.clone();
        self.controls
            .attach(protocol::LOCAL_PLAYER_ID, endpoint.controller);

        // Establish player 1 before accepting bandmates on the public listener.
        let (player_stream, conductor_stream) = self.connector.connect_local_player()?;
        let character = self.character;
        let devices = self.devices.clone();
        let player = thread::Builder::new()
            .name("local-player".into())
            .spawn(move || {
                let player = PlayerSession::join(
                    player_stream,
                    character,
                    protocol::Schedule::DEFAULT_MEMBERSHIP,
                    devices.volume.levels().player,
                )
                .map_err(|e| e.to_string())?;
                player
                    .run(devices, || false, || {})
                    .map_err(|e| e.to_string())
            })?;

        let result = conductor.host(conductor_stream, || {
            self.shutdown.requested() || !advertise()
        });
        let playback = player
            .join()
            .unwrap_or_else(|_| Err("Local player thread panicked".into()));
        session_result(result, playback)
    }
}

/// Closing one side of the local connection can also fail the other side.
fn session_result(conductor: Result<()>, player: std::result::Result<(), String>) -> Result<()> {
    match (conductor, player) {
        (Err(host), Err(local)) => Err(format!("Conductor: {host}. Local player: {local}").into()),
        (Err(error), _) => Err(error),
        (Ok(()), result) => result.map_err(Into::into),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_disconnect_preserves_the_conductor_failure() {
        let error =
            session_result(Err("listener failed".into()), Err("disconnected".into())).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Conductor: listener failed. Local player: disconnected"
        );
    }
}
