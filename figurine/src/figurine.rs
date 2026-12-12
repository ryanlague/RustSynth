//! Device startup, connections and shutdown for either session role.
use crate::{
    character::Character,
    conductor::{Conductor, HandoffPolicy},
    input::{ExitCallback, InputSource},
    network::{DisconnectCallback, FigurineConnector},
    player::PlayerSession,
    role::Role,
};
use controller::Controller;
use std::{
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub(crate) struct Figurine {
    character: Character,
    connector: Box<dyn FigurineConnector>,
    input: Box<dyn InputSource>,
    shutdown_requested: Arc<AtomicBool>,
}

impl Figurine {
    pub(crate) fn new(
        character: Character,
        connector: Box<dyn FigurineConnector>,
        input: Box<dyn InputSource>,
    ) -> Self {
        Self {
            character,
            connector,
            input,
            shutdown_requested: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn run(mut self, role: Role) -> Result<()> {
        match role {
            Role::Conductor {
                song,
                handoff_policy,
            } => self.host(&song, handoff_policy),
            Role::Bandmate => self.join(),
        }
    }

    fn host(&mut self, song: &str, handoff_policy: HandoffPolicy) -> Result<()> {
        let endpoint = self.connector.listen_for_connections()?;
        let conductor = Conductor::new(endpoint.listener, handoff_policy, song)?;
        self.start_input(endpoint.controller, None)?;

        // Establish player 1 before accepting bandmates on the public listener.
        let (player_stream, conductor_stream) = self.connector.connect_local_player()?;
        let character = self.character;
        let player = thread::Builder::new()
            .name("local-player".into())
            .spawn(move || {
                let player =
                    PlayerSession::join(player_stream, character).map_err(|e| e.to_string())?;
                player.run().map_err(|e| e.to_string())
            })?;

        let result = conductor.host(conductor_stream, || self.shutdown_requested());
        let playback = player.join().map_err(|_| "Local player thread panicked")?;
        playback?;
        result
    }

    fn join(&mut self) -> Result<()> {
        let connection = self.connector.connect_to_conductor()?;
        let player = PlayerSession::join(connection.stream, self.character)?;
        let name = player.name;
        self.start_input(connection.controller, Some(connection.disconnect))?;
        let result = player.run();
        if self.shutdown_requested() {
            log::info!("{name} left the session.");
            return Ok(());
        }
        result
    }

    fn shutdown_requested(&self) -> bool {
        self.shutdown_requested.load(Ordering::Acquire)
    }

    fn start_input(
        &mut self,
        controller: Controller,
        disconnect: Option<DisconnectCallback>,
    ) -> std::io::Result<()> {
        let exit = self.exit_callback(disconnect);
        self.input.start(controller, exit)
    }

    fn exit_callback(&self, disconnect: Option<DisconnectCallback>) -> ExitCallback {
        let shutdown_requested = Arc::clone(&self.shutdown_requested);
        Arc::new(move || {
            // Q and a shutdown signal can arrive together. Only the first request disconnects.
            if shutdown_requested.swap(true, Ordering::AcqRel) {
                return;
            }
            // The conductor polls the flag. A bandmate may be blocked waiting for a command.
            if let Some(disconnect) = &disconnect
                && let Err(error) = disconnect()
            {
                log::warn!("Could not disconnect the player: {error}");
            }
        })
    }
}
