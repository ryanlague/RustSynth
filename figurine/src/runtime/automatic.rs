//! Keep the controls and lights alive across changes of network host.
use super::{Figurine, Result, bandmate::transient};
use crate::network::Discovery;
use std::{io, time::Instant};

impl Figurine {
    pub(super) fn automatic(&mut self, fallback: String) -> Result<()> {
        self.devices.automatic = true;

        self.network_provider.join_network()?;
        while !self.shutdown.requested() {
            let result = match self.connector.discover() {
                // A power-off during probing must not start a new session.
                _ if self.shutdown.requested() => return Ok(()),
                Ok(Discovery::Host(endpoint, advertise)) => {
                    let (song, tempo) = self
                        .devices
                        .recovery
                        .lock()
                        .unwrap()
                        .clone()
                        .unwrap_or_else(|| {
                            (fallback.clone(), crate::config::DEFAULT_TEMPO_PERCENT)
                        });
                    let mut lost = false;
                    let result = self.serve(endpoint, &song, tempo, || {
                        lost = !advertise();
                        !lost
                    });
                    if !lost {
                        return result;
                    }
                    Ok(())
                }
                Ok(Discovery::Join(connection)) => {
                    let result = self.play_session(
                        connection,
                        protocol::Schedule::DEFAULT_MEMBERSHIP,
                        &mut Instant::now(),
                    );
                    let result = self.shutdown.finish_attempt(result);
                    // An intentional end-session or removal is final.
                    if result.is_ok() {
                        return Ok(());
                    }
                    result
                }
                Err(e) => Err(e.into()),
            };
            self.controls.detach();
            self.devices.status.reconnecting();
            if let Err(error) = result {
                if !error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| transient(e) || e.kind() == io::ErrorKind::AddrInUse)
                {
                    return Err(error);
                }
                log::debug!("Rediscovering band: {error}");
            }
            self.shutdown
                .wait_for_retry(crate::config::discovery::RETRY_INTERVAL);
        }
        Ok(())
    }
}
