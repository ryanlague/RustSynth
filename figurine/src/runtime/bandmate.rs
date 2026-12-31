//! Join the conductor and recover from transient network failures.
use super::{Figurine, Result};
use crate::player::PlayerSession;
use std::{
    error::Error,
    time::{Duration, Instant},
};

impl Figurine {
    pub(super) fn join(&mut self, schedule: protocol::Schedule) -> Result<()> {
        let mut recovering_since = Instant::now();
        while !self.shutdown.requested() {
            let result = self.join_once(schedule, &mut recovering_since);
            let Err(error) = self.shutdown.finish_attempt(result) else {
                return Ok(());
            };
            self.controls.detach();
            self.devices.status.reconnecting();
            let Some(delay) = self.retry_delay(error.as_ref()) else {
                return Err(error);
            };
            if self.shutdown.requested() {
                break;
            }
            let remaining = self
                .recovery_timeout
                .saturating_sub(recovering_since.elapsed());
            let wait = delay.min(remaining);
            if wait < remaining {
                log::warn!("{error}. Retrying in {wait:?}.");
            } else {
                log::warn!("{error}. Recovery window closes in {wait:?}.");
            }
            self.shutdown.wait_for_retry(wait);
            if !self.shutdown.requested() {
                self.check_recovery_window(recovering_since)
                    .map_err(|timeout| format!("{timeout}. Last error: {error}"))?;
            }
        }
        Ok(())
    }

    fn retry_delay(&self, error: &(dyn Error + 'static)) -> Option<Duration> {
        let delay = self.network_provider.retry_delay()?;
        let error = error.downcast_ref::<std::io::Error>()?;
        transient(error).then_some(delay)
    }

    // An in-flight operation can outlast the window. Don't start another one.
    fn check_recovery_window(&self, started: Instant) -> Result<()> {
        if self.network_provider.retry_delay().is_some()
            && started.elapsed() >= self.recovery_timeout
        {
            return Err(format!(
                "Bandmate recovery timed out after {:?}",
                self.recovery_timeout
            )
            .into());
        }
        Ok(())
    }

    fn join_once(
        &mut self,
        schedule: protocol::Schedule,
        recovering_since: &mut Instant,
    ) -> Result<()> {
        self.network_provider.join_network()?;
        if self.shutdown.requested() {
            return Ok(());
        }
        self.check_recovery_window(*recovering_since)?;
        let connection = self.connector.connect_to_conductor()?;
        self.play_session(connection, schedule, recovering_since)
    }

    pub(super) fn play_session(
        &mut self,
        connection: crate::network::BandmateConnection,
        schedule: protocol::Schedule,
        recovering_since: &mut Instant,
    ) -> Result<()> {
        self.shutdown.set_disconnect(connection.disconnect);
        if self.shutdown.requested() {
            return Ok(());
        }
        self.check_recovery_window(*recovering_since)?;
        let player = PlayerSession::join(
            connection.stream,
            self.character,
            schedule,
            self.devices.volume.levels().player,
        )?;
        let name = player.name;
        self.controls.attach(player.id, connection.controller);
        // A handshake followed by a truncated song is still a failed attempt.
        let mut ready = false;
        let result = player.run(
            self.devices.clone(),
            || self.shutdown.requested(),
            || ready = true,
        );
        if ready {
            *recovering_since = Instant::now();
        }
        if self.shutdown.requested() {
            log::info!("{name} left the session.");
        }
        result
    }
}

pub(super) fn transient(error: &std::io::Error) -> bool {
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
