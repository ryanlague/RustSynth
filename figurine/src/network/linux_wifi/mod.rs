//! Own a temporary NetworkManager profile for one figurine session.
mod config;
mod nmcli;
mod profile;
#[cfg(test)]
mod tests;

use super::{NetworkProvider, pairing::PairingMechanism};

pub(crate) use config::HOTSPOT_IP;
use config::{CHECK_INTERVAL, MAX_ACTIVATION_FAILURES, RETRY};
use profile::{Mode, Profile};
use std::{
    io::{Error, ErrorKind, Result},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

// Created only after NetworkManager accepts the temporary profile.
struct RegisteredProfile {
    previous: Option<String>,
    failures: u8,
}

impl RegisteredProfile {
    fn activate(&mut self, profile: &Profile) -> Result<()> {
        match profile.activate() {
            Ok(()) => {
                self.failures = 0;
                Ok(())
            }
            Err(error) if matches!(error.kind(), ErrorKind::NotConnected | ErrorKind::TimedOut) => {
                // Some drivers report a rejected passphrase as a generic activation failure.
                self.failures = self.failures.saturating_add(1);
                if self.failures < MAX_ACTIVATION_FAILURES {
                    return Err(error);
                }
                Err(Error::other(format!(
                    "Wi-Fi activation failed {} times. Check the passphrase and interface settings. Last failure: {error}",
                    self.failures
                )))
            }
            Err(error) => Err(error),
        }
    }
}

pub(crate) struct LinuxWifi {
    interface: String,
    pairing: Box<dyn PairingMechanism>,
    profile: Option<Arc<Profile>>,
    registered: Option<RegisteredProfile>,
    watchdog: Option<(mpsc::Sender<()>, thread::JoinHandle<()>)>,
}

impl LinuxWifi {
    pub(crate) fn new(pairing: Box<dyn PairingMechanism>) -> Result<Self> {
        Ok(Self::on_interface(config::interface()?, pairing))
    }

    fn on_interface(interface: String, pairing: Box<dyn PairingMechanism>) -> Self {
        Self {
            interface,
            pairing,
            profile: None,
            registered: None,
            watchdog: None,
        }
    }

    // A missing SSID or dropped connection should only retry Wi-Fi, not pairing.
    fn profile(&mut self, mode: Mode) -> Result<Arc<Profile>> {
        if let Some(profile) = &self.profile {
            return Ok(Arc::clone(profile));
        }
        let credentials = match mode {
            Mode::AccessPoint => self.pairing.host()?,
            Mode::Client => self.pairing.join()?,
        };
        let profile = Arc::new(Profile::new(self.interface.clone(), credentials));
        self.profile = Some(Arc::clone(&profile));
        Ok(profile)
    }

    fn client_connected(&mut self, profile: &Profile) -> Result<bool> {
        let Some(registered) = &mut self.registered else {
            return Ok(false);
        };
        let Some(active) = profile.active_uuid()? else {
            return Ok(false);
        };
        if active == profile.uuid {
            profile.require_connected()?;
            registered.failures = 0;
            return Ok(true);
        }
        if registered.previous.as_ref() == Some(&active) {
            return Ok(false);
        }
        Err(Error::new(
            ErrorKind::NotConnected,
            format!(
                "Another network is active on {}. Waiting for it to disconnect",
                profile.interface
            ),
        ))
    }

    fn activate(&mut self, mode: Mode) -> Result<Arc<Profile>> {
        let profile = self.profile(mode)?;
        if matches!(mode, Mode::Client) {
            if self.client_connected(&profile)? {
                return Ok(profile);
            }
            profile.wait_for_ssid()?;
            // A rescan can take seconds. Check again before switching networks.
            if self.client_connected(&profile)? {
                return Ok(profile);
            }
        }

        let registered = match &mut self.registered {
            Some(registered) => registered,
            None => {
                let previous = profile.active_uuid()?;
                profile.add(mode)?;
                // Even the first activation can fail after disconnecting the old network.
                self.registered.insert(RegisteredProfile {
                    previous,
                    failures: 0,
                })
            }
        };
        registered.activate(&profile)?;
        Ok(profile)
    }

    // Wi-Fi checks must never block the conductor's timing loop.
    fn watch_hotspot(&mut self, profile: Arc<Profile>) -> Result<()> {
        let (stop, rx) = mpsc::channel();

        let worker = thread::Builder::new()
            .name("hotspot".into())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(CHECK_INTERVAL) {
                    if let Err(error) = profile.recover_hotspot() {
                        log::warn!("Cannot restore hotspot: {error}");
                    }
                }
            })?;
        self.watchdog = Some((stop, worker));
        Ok(())
    }
}

impl NetworkProvider for LinuxWifi {
    fn name(&self) -> &'static str {
        "hotspot"
    }

    fn init_network(&mut self) -> Result<()> {
        let profile = self.activate(Mode::AccessPoint)?;
        self.watch_hotspot(profile)
    }

    fn join_network(&mut self) -> Result<()> {
        self.activate(Mode::Client)?;
        Ok(())
    }

    fn retry_delay(&self) -> Option<Duration> {
        Some(RETRY)
    }

    fn disconnect(&mut self) -> Result<()> {
        if let Some((stop, worker)) = self.watchdog.take() {
            drop(stop);
            if worker.join().is_err() {
                log::warn!("Hotspot monitor exited unexpectedly");
            }
        }
        if let (Some(registered), Some(profile)) = (self.registered.take(), self.profile.take()) {
            profile.remove_and_restore(registered.previous.as_deref())?;
        }
        Ok(())
    }
}
