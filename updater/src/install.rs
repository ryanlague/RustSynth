//! Common selection, storage and staging for every transport.
use crate::{
    bundle::{self, Kind, Manifest},
    source::Source,
    state::{Home, Installed, Pair, Pending, State, now},
};
use anyhow::{Result, ensure};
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

pub fn clean(home: &Home, s: &State) -> Result<()> {
    // Only these private directories are managed by the updater.
    for directory in ["cache", device::SLOTS, "work"] {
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
                device::SLOTS => s.slots().any(|item| home.slot(&item.manifest) == path),
                _ => false,
            };
            let name = file.file_name();
            let name = name.to_string_lossy();
            let owned = match directory {
                "work" => name.starts_with(".tmp"),
                device::SLOTS => device::valid_digest(&name),
                _ => name
                    .strip_suffix(".bundle")
                    .is_some_and(device::valid_digest),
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
        fs::File::open(home.root.join(device::SLOTS))?.sync_all()?;
    }
    tmp.persist(home.cache(m))?;
    Ok(())
}

fn describe(home: &Home, m: &Manifest) {
    println!(
        "{}: {:?} {} · {} bytes download + {} installed · requires {} · {} files",
        home.hardware.id,
        m.kind,
        m.version,
        m.bytes,
        m.installed_size(),
        m.requires,
        m.files.len()
    );
}

pub fn preview(home: &Home, state: &State, sources: &mut [Box<dyn Source>]) -> Result<()> {
    let mut planned_bytes = 0;
    for (signed, _) in crate::selection::select(home, state, sources)? {
        let m = &signed.manifest;
        describe(home, m);
        let previous = state.active.as_ref().map(|pair| pair.manifest(m.kind));
        for change in m.changes(previous) {
            println!("  {change}");
        }
        reserve(home, m, planned_bytes + m.bytes)?;
        planned_bytes += m.bytes + m.installed_size();
    }
    Ok(())
}

pub fn stage_updates(
    home: &Home,
    s: &mut State,
    sources: &mut [Box<dyn Source>],
    boot: &str,
) -> Result<()> {
    let offers = crate::selection::select(home, s, sources)?;
    clean(home, s)?;
    for (signed, indices) in offers {
        let m = &signed.manifest;
        let kind = m.kind;
        describe(home, m);
        let mut result = Err(anyhow::anyhow!("no matching source"));
        for i in indices {
            result = stage(home, m, sources[i].as_ref());
            match &result {
                Ok(()) => break,
                Err(error) => eprintln!("Transfer failed for {}: {error}", m.version),
            }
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
    s.last_check = Some(now());
    s.failures = 0;
    home.save(s)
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
            Installed::staged(&p.signed)
        } else if let Some(active) = &s.active
            && compatible(&sw.manifest, active.content.manifest())
        {
            active.content.clone()
        } else {
            continue;
        };
        return Some(Pair {
            software: Installed::staged(sw),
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
    s.pending
        .retain(|kind, p| p.signed.manifest.version > pair.manifest(*kind).version);
    s.previous = s.active.replace(pair);
    s.trial = None;
}

/// Recovery may already have staged a replacement of the same kind.
pub fn reject(s: &mut State, failed: &Manifest) {
    s.pending
        .retain(|_, p| p.signed.manifest.sha256 != failed.sha256);
    s.cache
        .retain(|_, signed| signed.manifest.sha256 != failed.sha256);
    s.rejected.push(failed.sha256.clone());
    if s.rejected.len() > 16 {
        s.rejected.remove(0);
    }
}
