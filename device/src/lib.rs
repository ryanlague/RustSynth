//! Shared provisioning and update contracts. No audio, networking or signing code.
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const PIXELS: usize = 24;
#[derive(Debug, Deserialize)]
pub struct Hardware {
    pub id: String,
    pub platform: String,
    pub button: Button,
    pub ring: Ring,
}
#[derive(Debug, Deserialize)]
pub struct Button {
    pub chip: String,
    pub gpio: u32,
}
#[derive(Debug, Deserialize)]
pub struct Ring {
    pub spi: String,
    pub pixels: usize,
}

pub fn hardware(id: &str) -> Result<Hardware, String> {
    if id == "development" {
        let mut board = hardware("pi-4")?;
        board.id = id.into();
        board.platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        return Ok(board);
    }
    let json = match id {
        "pi-4" => include_str!("../../hardware/pi-4.json"),
        "pi-zero-2-w" => include_str!("../../hardware/pi-zero-2-w.json"),
        _ => return Err(format!("Unknown hardware {id:?}")),
    };
    let h: Hardware = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if h.id != id
        || h.ring.pixels != PIXELS
        || !h.ring.spi.starts_with("/dev/spidev")
        || !h.button.chip.starts_with("/dev/gpiochip")
        || h.button.gpio > 27
    {
        return Err(format!("Invalid wiring for {id}"));
    }
    Ok(h)
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Updates {
    pub security: bool,
    pub software: bool,
    pub content: bool,
}
impl Updates {
    /// Recheck the device's policy before staging or activating an update.
    pub fn load(root: &Path) -> io::Result<Self> {
        #[derive(Deserialize)]
        struct Preferences {
            #[serde(default)]
            updates: Updates,
        }

        match read::<Preferences>(&root.join(PREFERENCES_FILE)) {
            Ok(p) => Ok(p.updates),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            security: true,
            software: true,
            content: true,
        }
    }
}

#[derive(Default, Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Report {
    pub hardware: String,
    pub software: String,
    pub software_updated: Option<String>,
    pub content: String,
    pub content_digest: String,
    pub content_updated: Option<String>,
    pub protocol: u16,
    pub updater: Option<String>,
    pub pending_software: Option<String>,
    pub pending_content: Option<String>,
    pub offer: Option<Offer>,
    pub last_check: Option<String>,
    pub attention: bool,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "{}", self.hardware)?;
        for (label, version, activated) in [
            ("Software", &self.software, &self.software_updated),
            ("Content", &self.content, &self.content_updated),
        ] {
            writeln!(
                f,
                "  {label:8} {version} · activated {}",
                activated.as_deref().unwrap_or("unknown")
            )?;
        }
        write!(
            f,
            "  Playback protocol {} · updater {}",
            self.protocol,
            self.updater.as_deref().unwrap_or("unmanaged")
        )?;
        for (label, value) in [
            ("Pending software", &self.pending_software),
            ("Pending content", &self.pending_content),
            ("Last update check", &self.last_check),
        ] {
            if let Some(value) = value {
                write!(f, "\n  {label} {value}")?;
            }
        }
        if self.attention {
            write!(f, "\n  Update needs attention")?;
        }
        Ok(())
    }
}

// File and environment names are shared by the launcher and the player.
pub const DEVICE_FILE: &str = ".figurine/device.json";
pub const PREFERENCES_FILE: &str = ".figurine/preferences.json";
pub const REPORT: &str = "report.json";
pub const SLOTS: &str = "slots";
pub const VALIDATE: &str = "BANDMATES_VALIDATE";
pub const HOME: &str = "BANDMATES_HOME";
pub const PREVIOUS_ROOT: &str = "BANDMATES_PREVIOUS_ROOT";
pub const CONTENT_ROOT: &str = "BANDMATES_CONTENT_ROOT";
pub const READY: &str = "BANDMATES_READY";
pub const OFFER: &str = "offer.json";
pub const APPLIED: &str = "applied";
pub const DIGEST_LEN: usize = 64;

pub fn home() -> Option<PathBuf> {
    std::env::var_os(HOME).map(PathBuf::from)
}
pub fn read<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    serde_json::from_slice(&fs::read(path)?).map_err(io::Error::other)
}

/// Serialize replacing a staged offer with applying it in the player.
/// Never hold this lock during discovery or a download.
pub fn content_lock(root: &Path) -> io::Result<fs::File> {
    let file = fs::File::create(root.join("content.lock"))?;
    file.lock()?;
    Ok(file)
}

#[derive(Deserialize, Serialize, Clone, PartialEq, Eq, Debug)]
pub struct Offer {
    pub digest: String,
    pub version: String,
}
impl Offer {
    pub fn valid(&self) -> bool {
        valid_digest(&self.digest)
    }
}

pub fn valid_digest(value: &str) -> bool {
    value.len() == DIGEST_LEN && value.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn definitions_and_partial_preferences() {
        for id in ["pi-4", "pi-zero-2-w"] {
            let hw = hardware(id).unwrap();
            assert_eq!(hw.platform, "linux-arm64");
            assert_eq!(hw.button.gpio, 17);
        }
        assert!(hardware("../pi-4").is_err());
        let options: Updates = serde_json::from_str(r#"{"content":false}"#).unwrap();
        assert!(options.security && options.software && !options.content);
        assert!(serde_json::from_str::<Updates>(r#"{"contents":true}"#).is_err());
    }
}
