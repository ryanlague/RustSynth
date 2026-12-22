//! Device startup, connections and shutdown for either session role.
use crate::{
    conductor::Conductor,
    input::{ExitCallback, InputSource},
    network::{DisconnectCallback, FigurineConnector, NetworkManager},
    player::PlayerSession,
    role::Role,
};
use controller::Controller;
use rust_synth_engine::character::Character;
use std::{
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Default)]
struct Shutdown {
    requested: AtomicBool,
    forced: AtomicBool,
}

impl Shutdown {
    fn requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    fn request(&self, disconnect: Option<&DisconnectCallback>) {
        let repeated = self.requested.swap(true, Ordering::AcqRel);
        let Some(disconnect) = disconnect else { return };
        if !repeated {
            log::info!("Leave requested. Press Ctrl+C again to force disconnect.");
        } else if !self.forced.swap(true, Ordering::AcqRel)
            && let Err(error) = disconnect()
        {
            self.forced.store(false, Ordering::Release);
            log::warn!("Could not disconnect the player: {error}");
        }
    }
}

pub(crate) struct Figurine {
    character: Character,
    network_manager: Box<dyn NetworkManager>,
    connector: Box<dyn FigurineConnector>,
    input: Box<dyn InputSource>,
    shutdown: Arc<Shutdown>,
}

impl Figurine {
    pub(crate) fn new(
        character: Character,
        network_manager: Box<dyn NetworkManager>,
        connector: Box<dyn FigurineConnector>,
        input: Box<dyn InputSource>,
    ) -> Self {
        Self {
            character,
            network_manager,
            connector,
            input,
            shutdown: Arc::default(),
        }
    }

    pub(crate) fn run(mut self, role: Role) -> Result<()> {
        let result = match role {
            Role::Conductor { song } => self.host(&song),
            Role::Bandmate { schedule } => self.join(schedule),
        };
        let disconnect = self.network_manager.disconnect();
        if let Err(error) = result {
            if let Err(cleanup_error) = disconnect {
                log::warn!("Network cleanup failed: {cleanup_error}");
            }
            return Err(error);
        }
        disconnect?;
        Ok(())
    }

    fn host(&mut self, song: &str) -> Result<()> {
        self.network_manager.init_network()?;
        let endpoint = self.connector.listen_for_connections()?;
        let conductor = Conductor::new(endpoint.listener, song)?;
        self.start_input(endpoint.controller, None)?;

        // Establish player 1 before accepting bandmates on the public listener.
        let (player_stream, conductor_stream) = self.connector.connect_local_player()?;
        let character = self.character;
        let player = thread::Builder::new()
            .name("local-player".into())
            .spawn(move || {
                let player = PlayerSession::join(
                    player_stream,
                    character,
                    protocol::Schedule::DEFAULT_MEMBERSHIP,
                )
                .map_err(|e| e.to_string())?;
                player.run(|| false).map_err(|e| e.to_string())
            })?;

        let result = conductor.host(conductor_stream, || self.shutdown.requested());
        let playback = player
            .join()
            .unwrap_or_else(|_| Err("Local player thread panicked".into()));
        session_result(result, playback)
    }

    fn join(&mut self, schedule: protocol::Schedule) -> Result<()> {
        self.network_manager.join_network()?;
        let connection = self.connector.connect_to_conductor()?;
        let player = PlayerSession::join(connection.stream, self.character, schedule)?;
        let name = player.name;
        self.start_input(connection.controller, Some(connection.disconnect))?;
        let result = player.run(|| self.shutdown.requested());
        if !self.shutdown.forced.load(Ordering::Acquire) {
            result?;
        }
        if self.shutdown.requested() {
            log::info!("{name} left the session.");
        }
        Ok(())
    }

    fn start_input(
        &mut self,
        controller: Controller,
        disconnect: Option<DisconnectCallback>,
    ) -> std::io::Result<()> {
        let shutdown = Arc::clone(&self.shutdown);
        let exit: ExitCallback = Arc::new(move || shutdown.request(disconnect.as_ref()));
        self.input.start(controller, exit)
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
