//! One durable record selects a working software/content pair and a fallback.
use crate::bundle::{Kind, Manifest, Signed, key_bytes};
use anyhow::{Context, Result, ensure};
use ed25519_dalek::VerifyingKey;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::File,
    path::{Path, PathBuf},
};
pub fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .expect("UTC timestamp")
}

pub fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("missing parent")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut temp, value)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub repository: Option<String>,
    pub public_key: String,
    #[serde(default = "reserve")]
    pub reserve_mib: u64,
    #[serde(default)]
    pub peers: bool,
}
fn reserve() -> u64 {
    256
}

#[derive(Deserialize)]
struct Identity {
    hardware: String,
}
pub struct Home {
    pub root: PathBuf,
    pub hardware: device::Hardware,
    pub config: Config,
    pub key: VerifyingKey,
}
impl Home {
    pub fn open(root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        let id: Identity = device::read(&root.join(device::DEVICE_FILE))
            .context("device.json needs a hardware ID")?;
        let hardware = device::hardware(&id.hardware).map_err(anyhow::Error::msg)?;
        ensure!(
            hardware.id == "development" || cfg!(all(target_os = "linux", target_arch = "aarch64")),
            "wrong target OS or architecture for {}",
            hardware.id
        );
        let config: Config = device::read(&root.join("updater.json"))?;
        let key = VerifyingKey::from_bytes(&key_bytes(&config.public_key)?)?;
        ensure!(
            (16..=65536).contains(&config.reserve_mib),
            "invalid free-space reserve"
        );
        Ok(Self {
            root,
            hardware,
            config,
            key,
        })
    }
    pub fn options(&self) -> Result<device::Updates> {
        Ok(device::Updates::load(&self.root)?)
    }
    pub fn slot(&self, m: &Manifest) -> PathBuf {
        self.root.join(device::SLOTS).join(&m.sha256)
    }
    pub fn cache(&self, m: &Manifest) -> PathBuf {
        self.root.join("cache").join(m.asset())
    }
    pub fn state(&self) -> Result<State> {
        let path = self.root.join("state.json");
        if !path.try_exists()? {
            return Ok(State::default());
        }
        let s: State = device::read(&path)?;
        for signed in s.signed() {
            signed.verify(&self.key)?;
            ensure!(
                signed.manifest.compatible(&self.hardware),
                "state does not match device"
            )
        }
        Ok(s)
    }
    pub fn save(&self, s: &State) -> Result<()> {
        write(&self.root.join("state.json"), s)?;
        write(&self.root.join(device::REPORT), &s.report(&self.hardware))
    }
    pub fn lock(&self, name: &str) -> Result<File> {
        let lock = File::create(self.root.join(name))?;
        lock.try_lock().context("another updater is active")?;
        Ok(lock)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Installed {
    pub signed: Signed,
    pub activated: String,
}
impl Installed {
    pub fn staged(signed: &Signed) -> Self {
        Self {
            signed: signed.clone(),
            activated: String::new(),
        }
    }

    pub fn manifest(&self) -> &Manifest {
        &self.signed.manifest
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Pair {
    pub software: Installed,
    pub content: Installed,
}
impl Pair {
    /// Security and feature releases update the same software installation.
    pub fn manifest(&self, kind: Kind) -> &Manifest {
        match kind {
            Kind::Content => self.content.manifest(),
            Kind::Security | Kind::Software => self.software.manifest(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Pending {
    pub signed: Signed,
    pub boot: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct State {
    pub active: Option<Pair>,
    pub previous: Option<Pair>,
    pub pending: BTreeMap<Kind, Pending>,
    pub cache: BTreeMap<Kind, Signed>,
    pub trial: Option<Pair>,
    pub rejected: Vec<String>,
    pub last_check: Option<String>,
    pub failures: u32,
}
impl State {
    pub fn signed(&self) -> impl Iterator<Item = &Signed> {
        self.slots().chain(self.cache.values())
    }

    // A cached bundle for peers does not need a second, unpacked copy.
    pub fn slots(&self) -> impl Iterator<Item = &Signed> {
        self.active
            .iter()
            .chain(&self.previous)
            .chain(&self.trial)
            .flat_map(|p| [&p.software.signed, &p.content.signed])
            .chain(self.pending.values().map(|p| &p.signed))
    }
    pub fn active(&self) -> Result<&Pair> {
        self.active
            .as_ref()
            .context("provision a software and content pair first")
    }
    pub fn report(&self, h: &device::Hardware) -> device::Report {
        let mut report = device::Report {
            hardware: h.id.clone(),
            updater: Some(env!("CARGO_PKG_VERSION").into()),
            protocol: protocol::PLAYBACK_VERSION,
            last_check: self.last_check.clone(),
            attention: self.failures >= 3,
            ..Default::default()
        };
        if let Some(p) = &self.active {
            report.software = p.software.manifest().version.to_string();
            report.content = p.content.manifest().version.to_string();
            report.content_digest = p.content.manifest().sha256.clone();
            report.software_updated = Some(p.software.activated.clone());
            report.content_updated = Some(p.content.activated.clone());
        }
        report.pending_software = self
            .pending
            .values()
            .filter(|p| !p.signed.manifest.kind.content())
            .map(|p| &p.signed.manifest.version)
            .max()
            .map(ToString::to_string);
        report.pending_content = self
            .pending
            .get(&Kind::Content)
            .map(|p| p.signed.manifest.version.to_string());
        report
    }
}
