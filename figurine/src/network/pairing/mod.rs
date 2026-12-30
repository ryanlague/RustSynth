//! Obtain band credentials independently of how the radio connects.
mod stored;

use std::io::{Error, Result};
pub(super) use stored::SECRET_PREFIX;
pub(crate) use stored::StoredPairing;

const MAX_SSID_BYTES: usize = 32;
const PASSPHRASE_LENGTH: std::ops::RangeInclusive<usize> = 8..=63;

pub(crate) trait PairingMechanism {
    /// Provide credentials for the conductor’s access point.
    fn host(&mut self) -> Result<WifiCredentials>;
    /// Obtain credentials for a bandmate joining the conductor.
    fn join(&mut self) -> Result<WifiCredentials>;
}

pub(crate) struct WifiCredentials {
    ssid: String,
    password: String,
}

impl WifiCredentials {
    pub(super) fn new(ssid: String, password: &str) -> Result<Self> {
        if ssid.trim().is_empty()
            || ssid.len() > MAX_SSID_BYTES
            || ssid.contains(['\n', '\r', '\0'])
        {
            return Err(Error::other(format!(
                "Provide a 1–{MAX_SSID_BYTES} byte SSID"
            )));
        }
        if !PASSPHRASE_LENGTH.contains(&password.len())
            || password.trim() != password
            || !password.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
        {
            return Err(Error::other(format!(
                "Expected an {}–{} character ASCII passphrase",
                PASSPHRASE_LENGTH.start(),
                PASSPHRASE_LENGTH.end()
            )));
        }
        Ok(Self {
            ssid,
            password: password.into(),
        })
    }

    pub(super) fn ssid(&self) -> &str {
        &self.ssid
    }

    pub(super) fn password(&self) -> &str {
        &self.password
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_limits_apply_to_every_pairing_method() {
        let valid = |ssid: &str, key: &str| WifiCredentials::new(ssid.into(), key).is_ok();
        for ssid in [" ", "band\nname", "bad\0name", &"é".repeat(17)] {
            assert!(!valid(ssid, "test passphrase"));
        }
        for key in ["1234567", " spaces ", "line\nbreak", &"a".repeat(64)] {
            assert!(!valid("Band", key));
        }
        assert!(valid(&"é".repeat(16), "12345678"));
        assert!(valid("Band", &"a".repeat(63)));
    }
}
