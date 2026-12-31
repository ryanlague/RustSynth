//! All sources return untrusted bytes. Only the installer can accept an update.
use crate::bundle::{MAX_INDEX, Manifest, Signed};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub trait Source {
    fn list(&mut self) -> Result<Vec<Signed>>;
    fn fetch(&self, m: &Manifest, file: &mut File) -> Result<()>;
}

pub fn directory(path: PathBuf) -> Vec<Box<dyn Source>> {
    vec![Box::new(Directory(path))]
}

pub fn configured(home: &crate::state::Home, internet: bool) -> Vec<Box<dyn Source>> {
    use crate::peer;
    let mut sources: Vec<Box<dyn Source>> = Vec::new();
    if internet && let Some(repo) = &home.config.repository {
        match Github::new(repo, &home.root.join("github.token")) {
            Ok(source) => sources.push(Box::new(source)),
            Err(e) => eprintln!("Private release credentials unavailable: {e}"),
        }
    }
    if home.config.peers {
        match peer::Tls::load(home).and_then(|tls| peer::discover(tls.client)) {
            Ok(peers) => sources.extend(peers),
            Err(e) => eprintln!("Peer discovery failed: {e}"),
        }
    }
    sources
}

pub struct Directory(pub PathBuf);
impl Source for Directory {
    fn list(&mut self) -> Result<Vec<Signed>> {
        let mut entries = vec![];
        for item in fs::read_dir(&self.0)? {
            let file = item?;
            if file
                .file_name()
                .to_string_lossy()
                .ends_with(".manifest.json")
            {
                ensure!(file.metadata()?.len() <= MAX_INDEX, "oversized manifest");
                entries.push(device::read(&file.path())?)
            }
        }
        Ok(entries)
    }
    fn fetch(&self, m: &Manifest, file: &mut File) -> Result<()> {
        std::io::copy(
            &mut File::open(self.0.join(m.asset()))?.take(m.bytes + 1),
            file,
        )?;
        Ok(())
    }
}

pub struct Github {
    repo: String,
    token: String,
    assets: HashMap<String, u64>,
}

#[derive(Deserialize)]
struct Release {
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    id: u64,
    size: u64,
}

impl Github {
    pub fn new(repo: &str, token: &Path) -> Result<Self> {
        ensure!(
            repo.split('/').count() == 2
                && repo.split('/').all(|s| !s.is_empty()
                    && s != "."
                    && s != ".."
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))),
            "invalid repository"
        );
        let token = fs::read_to_string(token)?.trim().to_string();
        ensure!(
            !token.is_empty()
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "invalid token"
        );
        Ok(Self {
            repo: repo.into(),
            token,
            assets: HashMap::new(),
        })
    }

    // Feed the token through stdin. curl drops Authorization on cross-host redirects.
    fn get(&self, suffix: &str, limit: u64, out: &mut impl Write) -> Result<()> {
        let url = format!(
            "https://api.github.com/repos/{}/releases{suffix}",
            self.repo
        );
        let accept = if suffix.starts_with("/assets/") {
            "application/octet-stream"
        } else {
            "application/vnd.github+json"
        };
        let mut child = Command::new("curl")
            .args([
                "-q",
                "--proto",
                "=https",
                "--silent",
                "--fail",
                "--location",
                "--max-redirs",
                "3",
                "--connect-timeout",
                "8",
                "--max-time",
                "600",
                "--limit-rate",
                "1M",
                "--header",
                &format!("Accept: {accept}"),
                "--config",
                "-",
                &url,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let copied = (|| -> Result<u64> {
            writeln!(
                child.stdin.take().unwrap(),
                "header = \"Authorization: Bearer {}\"",
                self.token
            )?;
            Ok(std::io::copy(
                &mut child.stdout.take().unwrap().take(limit + 1),
                out,
            )?)
        })();
        if !matches!(copied,Ok(n) if n<=limit) {
            let _ = child.kill();
        }
        let status = child.wait()?;
        ensure!(
            copied? <= limit && status.success(),
            "GitHub download failed ({status})"
        );
        Ok(())
    }
}

impl Source for Github {
    fn list(&mut self) -> Result<Vec<Signed>> {
        let mut bytes = vec![];
        self.get("?per_page=30", 4 * 1024 * 1024, &mut bytes)?;
        let releases: Vec<Release> = serde_json::from_slice(&bytes)?;
        let mut results = vec![];
        for r in releases.into_iter().filter(|r| !r.draft && !r.prerelease) {
            for a in &r.assets {
                if a.name.ends_with(".manifest.json") && a.size <= MAX_INDEX {
                    bytes.clear();
                    self.get(&format!("/assets/{}", a.id), MAX_INDEX, &mut bytes)?;
                    let signed: Signed = serde_json::from_slice(&bytes)?;
                    let m = &signed.manifest;
                    if let Some(asset) = r
                        .assets
                        .iter()
                        .find(|f| f.name == m.asset() && f.size == m.bytes)
                    {
                        self.assets.insert(asset.name.clone(), asset.id);
                        results.push(signed);
                    }
                }
            }
        }
        Ok(results)
    }
    fn fetch(&self, m: &Manifest, file: &mut File) -> Result<()> {
        let id = self
            .assets
            .get(&m.asset())
            .context("missing GitHub asset")?;
        self.get(&format!("/assets/{id}"), m.bytes, file)
    }
}
