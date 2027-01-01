//! A bundle is a signed inventory and a stream of concatenated regular files.
//! No archive paths, symlinks, permissions or expansion ratios come from a tar reader.
use anyhow::{Context, Result, ensure};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

pub const MAX_INDEX: u64 = 512 * 1024;
pub const MAX_BUNDLE: u64 = 256 * 1024 * 1024;
pub const FORMAT: u8 = 1;
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Security,
    Software,
    Content,
}

impl Kind {
    pub fn enabled(self, options: device::Updates) -> bool {
        match self {
            Self::Security => options.security,
            Self::Software => options.software,
            Self::Content => options.content,
        }
    }
    pub fn content(self) -> bool {
        self == Self::Content
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u8,
    pub kind: Kind,
    pub version: Version,
    pub platform: String,
    pub hardware: Vec<String>,
    pub protocols: Vec<u16>,
    /// Content requires a player version. Player releases require a content version.
    pub requires: VersionReq,
    pub bytes: u64,
    pub sha256: String,
    pub files: Vec<Entry>,
}

impl Manifest {
    pub fn changes(&self, previous: Option<&Self>) -> Vec<String> {
        let mut old: std::collections::BTreeMap<_, _> = previous
            .into_iter()
            .flat_map(|m| &m.files)
            .map(|f| (&f.path, &f.sha256))
            .collect();
        let mut changes = Vec::new();
        for file in &self.files {
            let action = match old.remove(&file.path) {
                None => "add",
                Some(hash) if hash == &file.sha256 => continue,
                Some(_) => "update",
            };
            changes.push(format!("{action} {}", file.path));
        }
        changes.extend(old.keys().map(|path| format!("remove {path}")));
        changes
    }

    pub fn installed_size(&self) -> u64 {
        self.files
            .iter()
            .map(|f| f.bytes.div_ceil(4096) * 4096)
            .sum()
    }
    pub fn asset(&self) -> String {
        format!("{}.bundle", self.sha256)
    }
    pub fn compatible(&self, hardware: &device::Hardware) -> bool {
        self.hardware.contains(&hardware.id)
            && self.platform == hardware.platform
            && self.protocols.contains(&protocol::PLAYBACK_VERSION)
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            self.format == FORMAT && self.version.build.is_empty(),
            "unsupported release format or build metadata"
        );
        ensure!(
            !self.hardware.is_empty() && !self.protocols.is_empty(),
            "missing targets"
        );
        ensure!(
            self.bytes > 0 && self.bytes <= MAX_BUNDLE && device::valid_digest(&self.sha256),
            "invalid payload"
        );
        let mut seen = BTreeSet::new();
        let mut total = 0u64;
        for file in &self.files {
            let path = file.path.as_str();
            ensure!(
                seen.insert(path) && file.bytes > 0 && file.bytes <= MAX_BUNDLE,
                "duplicate or empty file"
            );
            ensure!(device::valid_digest(&file.sha256), "invalid file digest");
            total = total.checked_add(file.bytes).context("invalid sizes")?;
            let valid = if self.kind.content() {
                let parts = path.split('/').collect::<Vec<_>>();
                match parts.as_slice() {
                    ["data", "audio", name] => name.strip_suffix(".wav").is_some_and(|stem| {
                        !stem.is_empty()
                            && stem
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                    }),
                    [
                        "data",
                        "characters" | "sounds" | "drum_kits" | "songs" | "mixers" | "bands",
                        name,
                    ] => {
                        name.ends_with(".json")
                            && !name.starts_with('.')
                            && !name.contains('\\')
                            && !name.chars().any(char::is_control)
                    }
                    _ => false,
                }
            } else {
                matches!(path, "bin/figurine" | "bin/figurine-check")
            };
            ensure!(valid, "unexpected bundle entry {path:?}");
        }
        ensure!(total == self.bytes, "size mismatch");
        if !self.kind.content() {
            ensure!(seen.len() == 2, "missing executables")
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    pub manifest: Manifest,
    signature: String,
}
impl Signed {
    pub fn verify(&self, key: &VerifyingKey) -> Result<()> {
        let bytes = serde_json::to_vec(&self.manifest)?;
        key.verify_strict(
            &bytes,
            &Signature::from_slice(&hex::decode(&self.signature)?)?,
        )?;
        self.manifest.validate()
    }
}

pub fn key_bytes(text: &str) -> Result<[u8; 32]> {
    let mut key = [0; 32];
    hex::decode_to_slice(text.trim(), &mut key).context("expected a 32-byte hex key")?;
    Ok(key)
}

#[derive(clap::Args)]
pub struct Pack {
    #[arg(long)]
    pub kind: Kind,
    #[arg(long)]
    pub version: Version,
    #[arg(long)]
    pub requires: VersionReq,
    #[arg(long, value_delimiter = ',', required = true)]
    pub hardware: Vec<String>,
    /// Directory containing data/ or bin/.
    #[arg(long)]
    pub source: std::path::PathBuf,
    #[arg(long)]
    pub output: std::path::PathBuf,
}

pub fn pack(args: Pack, key: &SigningKey) -> Result<Signed> {
    let mut paths = vec![];
    if args.kind.content() {
        for folder in [
            "songs",
            "sounds",
            "characters",
            "drum_kits",
            "bands",
            "mixers",
            "audio",
        ] {
            let dir = format!("data/{folder}");
            let extension = if folder == "audio" {
                if !args.source.join(&dir).try_exists()? {
                    continue;
                }
                "wav"
            } else {
                "json"
            };
            for entry in fs::read_dir(args.source.join(&dir))? {
                let entry = entry?;
                if entry.path().extension().is_some_and(|e| e == extension) {
                    ensure!(
                        entry.file_type()?.is_file(),
                        "only regular files may be published"
                    );
                    paths.push(format!(
                        "{dir}/{}",
                        entry
                            .file_name()
                            .into_string()
                            .map_err(|_| anyhow::anyhow!("invalid filename"))?
                    ))
                }
            }
        }
        paths.sort()
    } else {
        paths = vec!["bin/figurine".into(), "bin/figurine-check".into()]
    }
    let targets = args
        .hardware
        .iter()
        .map(|id| device::hardware(id).map_err(anyhow::Error::msg))
        .collect::<Result<Vec<_>>>()?;
    let platform = targets.first().context("no target")?.platform.clone();
    ensure!(
        targets.iter().all(|h| h.platform == platform),
        "mixed platforms"
    );
    fs::create_dir_all(&args.output)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&args.output)?;
    let mut files = Vec::new();
    for path in paths {
        let mut input = File::open(args.source.join(&path))?;
        let mut hash = Sha256::new();
        let mut chunk = [0; 32768];
        let mut bytes = 0;
        loop {
            let n = input.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            hash.update(&chunk[..n]);
            tmp.write_all(&chunk[..n])?;
            bytes += n as u64;
        }
        files.push(Entry {
            path,
            bytes,
            sha256: hex::encode(hash.finalize()),
        });
    }
    let bytes = tmp.as_file().metadata()?.len();
    let sha256 = digest(tmp.path())?;
    let manifest = Manifest {
        format: FORMAT,
        kind: args.kind,
        version: args.version,
        platform,
        hardware: args.hardware,
        protocols: vec![protocol::PLAYBACK_VERSION],
        requires: args.requires,
        bytes,
        sha256,
        files,
    };
    manifest.validate()?;
    let signature = hex::encode(key.sign(&serde_json::to_vec(&manifest)?).to_bytes());
    let signed = Signed {
        manifest,
        signature,
    };
    let index = serde_json::to_vec_pretty(&signed)?;
    ensure!(index.len() as u64 <= MAX_INDEX, "manifest too large");
    tmp.persist(args.output.join(signed.manifest.asset()))?;
    let filename =
        format!("{:?}-{}.manifest.json", args.kind, signed.manifest.version).to_lowercase();
    fs::write(args.output.join(filename), index)?;
    Ok(signed)
}

pub fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(hex::encode(hash.finalize()))
}

/// Only called on a verified, size-bounded bundle in a fresh directory.
pub fn extract(m: &Manifest, path: &Path, dir: &Path) -> Result<()> {
    ensure!(
        fs::metadata(path)?.len() == m.bytes && digest(path)? == m.sha256,
        "payload verification failed"
    );
    let mut input = File::open(path)?;
    for file in &m.files {
        let dest = dir.join(&file.path);
        fs::create_dir_all(dest.parent().unwrap())?;
        let mut output = File::create_new(&dest)?;
        ensure!(
            io::copy(&mut Read::by_ref(&mut input).take(file.bytes), &mut output)? == file.bytes,
            "short read"
        );
        #[cfg(unix)]
        if !m.kind.content() {
            use std::os::unix::fs::PermissionsExt;
            output.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        output.flush()?;
        output.sync_all()?;
    }
    Ok(())
}

/// Recheck the installed bytes, including unlisted JSON files, before first use.
pub fn verify_slot(m: &Manifest, dir: &Path) -> Result<()> {
    fn inventory(root: &Path, names: &mut BTreeSet<std::path::PathBuf>) -> Result<()> {
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                inventory(&entry.path(), names)?
            } else {
                ensure!(kind.is_file(), "non-regular file in slot");
                names.insert(entry.path());
            }
        }
        Ok(())
    }
    let mut names = BTreeSet::new();
    inventory(dir, &mut names)?;
    let mut hash = Sha256::new();
    for entry in &m.files {
        let path = dir.join(&entry.path);
        ensure!(
            names.remove(&path) && fs::metadata(&path)?.len() == entry.bytes,
            "missing or corrupt {}",
            entry.path
        );
        io::copy(&mut File::open(path)?, &mut hash)?;
    }
    ensure!(
        names.is_empty() && hex::encode(hash.finalize()) == m.sha256,
        "installed files differ from signed inventory"
    );
    Ok(())
}
