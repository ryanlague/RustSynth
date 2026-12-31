//! Common selection, storage and staging for every transport.
use crate::{
    bundle::{self, Kind, Manifest},
    source::Source,
    state::{Home, Installed, Pair, Pending, State, now},
};
use anyhow::{Context, Result, ensure};
use std::fs;

pub fn fits(available: u64, reserve: u64, download: u64, installed: u64) -> bool {
    available
        .checked_sub(reserve)
        .and_then(|n| n.checked_sub(download))
        .is_some_and(|n| n >= installed)
}
fn reserve(home: &Home, m: &Manifest, download: u64) -> Result<()> {
    ensure!(
        fits(
            fs2::available_space(&home.root)?,
            home.config.reserve_mib * 1024 * 1024,
            download,
            m.installed_size()
        ),
        "insufficient storage for {} with required reserve",
        m.version
    );
    Ok(())
}

fn is_hash(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn clean(home: &Home, s: &State) -> Result<()> {
    // Only these private directories are managed by the updater.
    for directory in ["cache", "slots", "work"] {
        let dir = home.root.join(directory);
        fs::create_dir_all(&dir)?;
        ensure!(
            dir.symlink_metadata()?.is_dir(),
            "refusing to clean a symlink"
        );
        for file in fs::read_dir(&dir)? {
            let file = file?;
            let path = file.path();
            let keep = match directory {
                "cache" => s
                    .cache
                    .values()
                    .any(|item| home.cache(&item.manifest) == path),
                "slots" => s.slots().any(|item| home.slot(&item.manifest) == path),
                _ => false,
            };
            let name = file.file_name();
            let name = name.to_string_lossy();
            let owned = match directory {
                "work" => name.starts_with(".tmp"),
                "slots" => is_hash(&name),
                _ => name.strip_suffix(".bundle").is_some_and(is_hash),
            };
            if !keep && owned {
                if file.file_type()?.is_dir() {
                    fs::remove_dir_all(path)?
                } else {
                    fs::remove_file(path)?
                }
            }
        }
    }
    Ok(())
}

fn stage(home: &Home, m: &Manifest, source: &dyn Source) -> Result<()> {
    reserve(home, m, m.bytes)?;
    let work = home.root.join("work");
    let mut tmp = tempfile::NamedTempFile::new_in(&work)?;
    source.fetch(m, tmp.as_file_mut())?;
    tmp.as_file().sync_all()?;
    reserve(home, m, 0)?;
    let dir = tempfile::tempdir_in(&work)?;
    bundle::extract(m, tmp.path(), dir.path())?;
    let slot = home.slot(m);
    if slot.try_exists()? {
        bundle::verify_slot(m, &slot)?;
    } else {
        fs::rename(dir.path(), &slot)?;
        fs::File::open(home.root.join("slots"))?.sync_all()?;
    }
    tmp.persist(home.cache(m))?;
    Ok(())
}

pub fn check(
    home: &Home,
    s: &mut State,
    sources: &mut [Box<dyn Source>],
    boot: &str,
    dry: bool,
) -> Result<()> {
    let offers = crate::selection::select(home, s, sources)?;
    if !dry {
        clean(home, s)?
    }
    let mut planned_bytes = 0;
    for (signed, indices) in offers {
        let kind = signed.manifest.kind;
        let version = &signed.manifest.version;
        let m = &signed.manifest;
        println!(
            "{}: {:?} {} · {} bytes download + {} installed · requires {} · {} files",
            home.hardware.id,
            kind,
            version,
            m.bytes,
            m.installed_size(),
            m.requires,
            m.files.len()
        );
        if dry {
            let previous = s.active.as_ref().map(|pair| {
                if kind.content() {
                    pair.content.manifest()
                } else {
                    pair.software.manifest()
                }
            });
            for change in m.changes(previous) {
                println!("  {change}");
            }
            reserve(home, m, planned_bytes + m.bytes)?;
            planned_bytes += m.bytes + m.installed_size();
            continue;
        }
        let mut result = Err(anyhow::anyhow!("no matching source"));
        for i in indices {
            result = stage(home, m, sources[i].as_ref());
            if result.is_ok() {
                break;
            }
            eprintln!("Transfer failed for {version}, trying another source");
        }
        result?;
        if kind.content() {
            // A player may have activated the previous offer during download.
            // Preserve its receipt and slot until the supervisor confirms it.
            let _guard = device::content_lock(&home.root)?;
            if home.root.join(device::APPLIED).try_exists()? {
                continue;
            }
            let offer = home.root.join(device::OFFER);
            if offer.try_exists()? {
                fs::remove_file(offer)?;
            }
        }
        s.cache.insert(kind, signed.clone());
        s.pending.insert(
            kind,
            Pending {
                signed,
                boot: boot.into(),
            },
        );
        home.save(s)?;
        clean(home, s)?;
    }
    if !dry {
        s.last_check = Some(now());
        s.failures = 0;
        home.save(s)?;
    }
    Ok(())
}

pub fn compatible(sw: &Manifest, content: &Manifest) -> bool {
    !sw.kind.content()
        && content.kind.content()
        && sw.requires.matches(&content.version)
        && content.requires.matches(&sw.version)
}

pub fn next_pair(s: &State, boot: &str, options: device::Updates) -> Option<Pair> {
    let mut software: Vec<_> = s
        .pending
        .values()
        .filter(|p| {
            !p.signed.manifest.kind.content()
                && p.signed.manifest.kind.enabled(options)
                && (s.active.is_none() || p.boot != boot)
        })
        .collect();
    software.sort_by_key(|p| std::cmp::Reverse(&p.signed.manifest.version));
    for candidate in software {
        let sw = &candidate.signed;
        let content = if let Some(p) = s.pending.get(&Kind::Content)
            && options.content
            && compatible(&sw.manifest, &p.signed.manifest)
        {
            Installed {
                signed: p.signed.clone(),
                activated: String::new(),
            }
        } else if let Some(active) = &s.active
            && compatible(&sw.manifest, active.content.manifest())
        {
            active.content.clone()
        } else {
            continue;
        };
        return Some(Pair {
            software: Installed {
                signed: sw.clone(),
                activated: String::new(),
            },
            content,
        });
    }
    None
}

pub fn confirm(s: &mut State, mut pair: Pair) {
    let timestamp = now();
    for item in [&mut pair.software, &mut pair.content] {
        if item.activated.is_empty() {
            item.activated = timestamp.clone()
        }
    }
    s.pending.retain(|kind, p| {
        let current = if kind.content() {
            &pair.content
        } else {
            &pair.software
        };
        p.signed.manifest.version > current.manifest().version
    });
    s.previous = s.active.replace(pair);
    s.trial = None;
}

pub fn reject(s: &mut State, kind: Kind) {
    if let Some(p) = s.pending.remove(&kind) {
        s.cache.remove(&kind);
        s.rejected.push(p.signed.manifest.sha256);
        if s.rejected.len() > 16 {
            s.rejected.remove(0);
        }
    }
    s.trial = None;
}

pub fn provision(home: &Home, s: &mut State) -> Result<()> {
    ensure!(s.active.is_none(), "already provisioned");
    let pair = next_pair(s, "", home.options()?).context("missing compatible release pair")?;
    confirm(s, pair);
    home.save(s)
}
