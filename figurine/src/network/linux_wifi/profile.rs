//! Operations on one temporary Wi-Fi profile. Never remove a profile by name.
use super::{
    super::pairing::WifiCredentials,
    config::{HOTSPOT_IP, HOTSPOT_PREFIX},
    nmcli::{Nmcli, nmcli},
};
use std::io::{Error, ErrorKind, Result};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(super) enum Mode {
    AccessPoint,
    Client,
}

pub(super) struct Profile {
    pub interface: String,
    pub credentials: WifiCredentials,
    pub uuid: String,
    pub run: Nmcli,
}

impl Profile {
    pub fn new(interface: String, credentials: WifiCredentials) -> Self {
        Self {
            interface,
            credentials,
            uuid: Uuid::new_v4().to_string(),
            run: Box::new(nmcli),
        }
    }

    fn device_field(&self, field: &str) -> Result<String> {
        (self.run)(&["-g", field, "device", "show", &self.interface], None)
    }

    pub fn active_uuid(&self) -> Result<Option<String>> {
        let id = self.device_field("GENERAL.CON-UUID")?;
        Ok((!id.is_empty() && id != "--").then_some(id))
    }

    // NetworkManager can assign the profile UUID before DHCP completes.
    pub fn require_connected(&self) -> Result<()> {
        const NM_DEVICE_STATE_ACTIVATED: u32 = 100;
        let state = self.device_field("GENERAL.STATE")?;
        // nmcli may append a description, e.g. "100 (connected)".
        let code = state
            .split_whitespace()
            .next()
            .and_then(|n| n.parse::<u32>().ok())
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::InvalidData,
                    format!("Invalid Wi-Fi device state: {state:?}"),
                )
            })?;
        if code != NM_DEVICE_STATE_ACTIVATED {
            return Err(Error::new(
                ErrorKind::NotConnected,
                format!("Waiting for Wi-Fi on {} (state {state})", self.interface),
            ));
        }
        Ok(())
    }

    pub fn wait_for_ssid(&self) -> Result<()> {
        // Leave the current connection alone until the intended SSID is visible.
        let networks = (self.run)(
            &[
                "--escape",
                "no",
                "-g",
                "SSID",
                "device",
                "wifi",
                "list",
                "ifname",
                &self.interface,
                "--rescan",
                "yes",
            ],
            None,
        )?;
        if !networks.lines().any(|ssid| ssid == self.credentials.ssid()) {
            return Err(Error::new(
                ErrorKind::NotConnected,
                format!("Waiting for Wi-Fi network {}", self.credentials.ssid()),
            ));
        }
        Ok(())
    }

    pub fn add(&self, mode: Mode) -> Result<()> {
        const NM_SECRET_FLAG_NOT_SAVED: &str = "2";
        let address = format!("{HOTSPOT_IP}/{HOTSPOT_PREFIX}");
        let name = format!("{}-{}", engine::config::APP_NAME.display, self.uuid);
        let mut args = vec![
            "connection",
            "add",
            "save",
            "no",
            "type",
            "wifi",
            "ifname",
            &self.interface,
            "con-name",
            &name,
            "connection.uuid",
            &self.uuid,
            "autoconnect",
            "no",
            "ssid",
            self.credentials.ssid(),
            "wifi-sec.key-mgmt",
            "wpa-psk",
            "wifi-sec.psk-flags",
            NM_SECRET_FLAG_NOT_SAVED,
            "wifi-sec.proto",
            "rsn",
            "ipv6.method",
            "disabled",
            "ipv4.may-fail",
            "no",
        ];
        match mode {
            Mode::AccessPoint => {
                args.extend([
                    "wifi.mode",
                    "ap",
                    "wifi.band",
                    "bg",
                    "ipv4.method",
                    "shared",
                    "ipv4.addresses",
                    &address,
                ]);
            }
            Mode::Client => {
                args.extend([
                    "wifi.mode",
                    "infrastructure",
                    "ipv4.method",
                    "auto",
                    "ipv4.never-default",
                    "yes",
                ]);
            }
        }
        (self.run)(&args, None)?;
        Ok(())
    }

    pub fn recover_hotspot(&self) -> Result<()> {
        // A different active UUID may be an intentional switch by the user.
        if self.active_uuid()?.is_none() {
            self.activate()?;
        }
        Ok(())
    }

    pub fn activate(&self) -> Result<()> {
        log::info!(
            "Activating {} on {}",
            self.credentials.ssid(),
            self.interface
        );
        (self.run)(
            &[
                "connection",
                "up",
                "uuid",
                &self.uuid,
                "ifname",
                &self.interface,
                "passwd-file",
                "/dev/stdin",
            ],
            Some(self.credentials.password()),
        )?;
        log::info!("Wi-Fi ready on {}", self.interface);
        Ok(())
    }

    fn restore(&self, previous: Option<&str>) -> Result<()> {
        let Some(previous) = previous else {
            return Ok(());
        };
        if let Some(id) = self.active_uuid()?
            && id != self.uuid
        {
            return Ok(());
        }
        log::info!("Restoring previous Wi-Fi connection");
        (self.run)(
            &[
                "connection",
                "up",
                "uuid",
                previous,
                "ifname",
                &self.interface,
            ],
            None,
        )?;
        Ok(())
    }

    pub fn remove_and_restore(&self, previous: Option<&str>) -> Result<()> {
        let delete = (self.run)(&["connection", "delete", "uuid", &self.uuid], None);
        let restore = self.restore(previous);
        match (delete, restore) {
            (Err(delete), Err(restore)) => Err(Error::other(format!(
                "Could not delete temporary profile: {delete}. Could not restore Wi-Fi: {restore}"
            ))),
            (Err(error), _) | (_, Err(error)) => Err(error),
            _ => Ok(()),
        }
    }
}
