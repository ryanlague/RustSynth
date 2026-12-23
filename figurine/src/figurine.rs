//! Device startup, connections and shutdown for either session role.
use crate::{
    conductor::Conductor,
    input::{ExitCallback, InputSource},
    network::{DisconnectCallback, FigurineConnector, NetworkProvider},
    player::PlayerSession,
    role::Role,
};
use controller::Controller;
use engine::character::Character;
use std::{
    error::Error,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Default)]
struct Shutdown {
    requested: AtomicBool,
    forced: AtomicBool,
    disconnect: Mutex<Option<DisconnectCallback>>,
    retry_wakeup: Condvar,
}

impl Shutdown {
    fn requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    fn finish_attempt(&self, result: Result<()>) -> Result<()> {
        self.disconnect.lock().unwrap().take();
        if self.forced.load(Ordering::Acquire) {
            Ok(())
        } else {
            result
        }
    }

    fn wait_for_retry(&self, delay: Duration) {
        // A shutdown request wakes the retry loop without polling.
        let connection = self.disconnect.lock().unwrap();
        drop(
            self.retry_wakeup
                .wait_timeout_while(connection, delay, |_| !self.requested())
                .unwrap(),
        );
    }

    fn request(&self) {
        let repeated = self.requested.swap(true, Ordering::AcqRel);
        let connection = self.disconnect.lock().unwrap();
        self.retry_wakeup.notify_all();
        let Some(disconnect) = connection.as_ref() else {
            return;
        };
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
    network_provider: Box<dyn NetworkProvider>,
    connector: Box<dyn FigurineConnector>,
    input: Box<dyn InputSource>,
    input_started: bool,
    shutdown: Arc<Shutdown>,
}

impl Figurine {
    pub(crate) fn new(
        character: Character,
        network_provider: Box<dyn NetworkProvider>,
        connector: Box<dyn FigurineConnector>,
        input: Box<dyn InputSource>,
    ) -> Self {
        Self {
            character,
            network_provider,
            connector,
            input,
            input_started: false,
            shutdown: Arc::default(),
        }
    }

    pub(crate) fn run(mut self, role: Role) -> Result<()> {
        let result = match role {
            Role::Conductor { song } => self.host(&song),
            Role::Bandmate { schedule } => self.join(schedule),
        };
        let disconnect = self.network_provider.disconnect();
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
        if self.shutdown.requested() {
            return Ok(());
        }
        self.network_provider.init_network()?;
        if self.shutdown.requested() {
            return Ok(());
        }
        let endpoint = self.connector.listen_for_connections()?;
        let conductor = Conductor::new(endpoint.listener, song)?;
        self.start_input(endpoint.controller)?;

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
        while !self.shutdown.requested() {
            let result = self.join_once(schedule);
            let Err(error) = self.shutdown.finish_attempt(result) else {
                return Ok(());
            };
            let Some(delay) = self.retry_delay(error.as_ref()) else {
                return Err(error);
            };
            if !self.shutdown.requested() {
                log::warn!("{error}. Retrying in {delay:?}.");
                self.shutdown.wait_for_retry(delay);
            }
        }
        Ok(())
    }

    fn retry_delay(&self, error: &(dyn Error + 'static)) -> Option<Duration> {
        let delay = self.network_provider.retry_delay()?;
        let error = error.downcast_ref::<std::io::Error>()?;
        transient(error).then_some(delay)
    }

    fn join_once(&mut self, schedule: protocol::Schedule) -> Result<()> {
        self.network_provider.join_network()?;
        if self.shutdown.requested() {
            return Ok(());
        }
        let connection = self.connector.connect_to_conductor()?;
        *self.shutdown.disconnect.lock().unwrap() = Some(connection.disconnect);
        if self.shutdown.requested() {
            return Ok(());
        }
        let player = PlayerSession::join(connection.stream, self.character, schedule)?;
        let name = player.name;
        self.start_input(connection.controller)?;
        let result = player.run(|| self.shutdown.requested());
        if self.shutdown.requested() {
            log::info!("{name} left the session.");
        }
        result
    }

    pub(crate) fn exit_callback(&self) -> ExitCallback {
        let shutdown = Arc::clone(&self.shutdown);
        Arc::new(move || shutdown.request())
    }

    fn start_input(&mut self, controller: Controller) -> std::io::Result<()> {
        // Reconnecting replaces the socket, but the control address stays fixed.
        if !self.input_started {
            self.input.start(controller, self.exit_callback())?;
            self.input_started = true;
        }
        Ok(())
    }
}

fn transient(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(
        error.kind(),
        NotConnected
            | TimedOut
            | WouldBlock
            | NetworkDown
            | NetworkUnreachable
            | HostUnreachable
            | ConnectionRefused
            | ConnectionReset
            | ConnectionAborted
            | BrokenPipe
            | UnexpectedEof
            | AddrNotAvailable
    )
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
