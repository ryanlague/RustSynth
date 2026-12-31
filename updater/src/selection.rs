//! Pick a compatible pair, then retain all sources of each selected artifact.
use crate::{
    bundle::{Kind, Manifest, Signed},
    install::compatible,
    source::Source,
    state::{Home, State},
};
use anyhow::{Result, ensure};
use std::collections::BTreeMap;

type Offers = BTreeMap<(Kind, semver::Version, String), (Signed, Vec<usize>)>;

pub fn select(
    home: &Home,
    s: &State,
    sources: &mut [Box<dyn Source>],
) -> Result<Vec<(Signed, Vec<usize>)>> {
    let options = home.options()?;
    // An in-flight reload pins the candidate until the player acknowledges it.
    let pending_reload = home.root.join(device::OFFER).try_exists()?;
    let mut offers: Offers = BTreeMap::new();
    let mut contacted = false;
    let mut invalid = false;
    for (i, source) in sources.iter_mut().enumerate() {
        let entries = match source.list() {
            Ok(entries) => entries,
            Err(e) => {
                eprintln!("Update source unavailable: {e}");
                continue;
            }
        };
        contacted = true;
        for signed in entries {
            if let Err(e) = signed.verify(&home.key) {
                invalid = true;
                eprintln!("Invalid manifest: {e}");
                continue;
            }
            let m = &signed.manifest;
            if (m.kind.content() && pending_reload)
                || !m.compatible(&home.hardware)
                || !m.kind.enabled(options)
                || s.rejected.contains(&m.sha256)
            {
                continue;
            }
            if let Some(pair) = &s.active {
                let installed = if m.kind.content() {
                    &pair.content
                } else {
                    &pair.software
                };
                if m.version <= installed.manifest().version {
                    continue;
                }
            }
            if s.pending
                .get(&m.kind)
                .is_some_and(|p| p.signed.manifest.version >= m.version)
            {
                continue;
            }
            let key = (m.kind, m.version.clone(), m.sha256.clone());
            offers
                .entry(key)
                .or_insert_with(|| (signed, Vec::new()))
                .1
                .push(i);
        }
    }
    ensure!(contacted, "no available update sources");
    ensure!(
        !invalid || !offers.is_empty(),
        "no trusted releases in invalid inventory"
    );

    let mut pool: Vec<_> = offers
        .values()
        .map(|(signed, _)| &signed.manifest)
        .collect();
    if let Some(pair) = &s.active {
        pool.extend([pair.software.manifest(), pair.content.manifest()]);
    }
    pool.extend(
        s.pending
            .values()
            .map(|p| &p.signed.manifest)
            .filter(|m| m.kind.enabled(options)),
    );
    let choices = choose(&pool);
    if !offers.is_empty() && choices.is_empty() {
        eprintln!("No compatible release combination")
    }
    Ok(offers
        .into_iter()
        .filter_map(|(id, offer)| choices.contains(&id).then_some(offer))
        .collect())
}

// Prefer the newest runnable software, then the newest library it supports.
// Retain a compatible security-only alternative for devices with feature updates disabled.
fn choose(pool: &[&Manifest]) -> Vec<(Kind, semver::Version, String)> {
    let content = pool.iter().copied().filter(|m| m.kind.content());
    let software = pool.iter().copied().filter(|m| !m.kind.content());
    let Some((_, library)) = software
        .clone()
        .filter_map(|sw| {
            let lib = content
                .clone()
                .filter(|m| compatible(sw, m))
                .max_by_key(|m| &m.version)?;
            Some((sw, lib))
        })
        .max_by_key(|(sw, lib)| (&sw.version, &lib.version))
    else {
        return vec![];
    };
    let mut selected = vec![library];
    for kind in [Kind::Security, Kind::Software] {
        if let Some(sw) = software
            .clone()
            .filter(|m| m.kind == kind && compatible(m, library))
            .max_by_key(|m| &m.version)
        {
            selected.push(sw);
        }
    }
    selected
        .into_iter()
        .map(|m| (m.kind, m.version.clone(), m.sha256.clone()))
        .collect()
}
