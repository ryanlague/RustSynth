//! The hardware identity is fixed for a device process, independent of character.
use std::sync::OnceLock;
static HARDWARE: OnceLock<String> = OnceLock::new();

pub fn configure(id: Option<&str>) -> Result<(), String> {
    if let Some(id) = id {
        device::hardware(id)?;
        if HARDWARE.get_or_init(|| id.into()) != id {
            return Err("Device hardware changed during startup".into());
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn hardware() -> device::Hardware {
    device::hardware(HARDWARE.get().map_or("pi-4", String::as_str)).expect("validated wiring")
}

pub(crate) fn report() -> device::Report {
    let mut info: device::Report = device::home()
        .and_then(|p| device::read(&p.join(device::REPORT)).ok())
        .unwrap_or_default();
    info.hardware = HARDWARE
        .get()
        .cloned()
        .unwrap_or_else(|| "development".into());
    if info.software.is_empty() {
        info.software = env!("CARGO_PKG_VERSION").into();
    }
    if info.content.is_empty() {
        info.content = "local".into();
    }
    info.offer = offer();
    info.protocol = protocol::PLAYBACK_VERSION;
    info
}

pub fn load_content() -> Result<(), String> {
    if let Some(root) = std::env::var_os(device::PREVIOUS_ROOT) {
        engine::storage::reload::initial_root(root.into());
        engine::storage::characters::install()?;
        let candidate = std::env::var_os(device::CONTENT_ROOT).ok_or("missing staged content")?;
        return engine::storage::reload::reload(candidate.into(), None);
    }
    if let Some(root) = std::env::var_os(device::CONTENT_ROOT) {
        engine::storage::reload::initial_root(root.into());
    }
    engine::storage::characters::install()
}

pub fn validate_content() -> Result<(), String> {
    engine::storage::characters::validate_ownership()?;
    let songs = engine::storage::songs::names()?;
    if songs.is_empty() {
        return Err("No songs".into());
    }
    for song in songs {
        let score = engine::storage::songs::get(&song)?;
        if engine::assignment::AssignmentTrack::from_song(&score)?.is_empty() {
            return Err(format!("{song} has no playable tracks"));
        }
    }
    Ok(())
}

pub(crate) fn ready() -> std::io::Result<()> {
    if let Some(file) = std::env::var_os(device::READY) {
        std::fs::write(file, b"ready")?;
    }
    Ok(())
}

pub(crate) fn offer() -> Option<device::Offer> {
    let root = device::home()?;
    let offer: device::Offer = device::read(&root.join(device::OFFER)).ok()?;
    (offer.valid()
        && !root.join(device::APPLIED).exists()
        && device::Updates::load(&root).ok()?.content)
        .then_some(offer)
}

pub(crate) fn apply(digest: &str, song: &str) -> Result<(), String> {
    let root = device::home().ok_or("unmanaged device")?;
    let _guard = device::content_lock(&root).map_err(|e| e.to_string())?;
    let offer = offer()
        .filter(|o| o.digest == digest)
        .ok_or("content offer changed")?;
    engine::storage::reload::reload(root.join(device::SLOTS).join(&offer.digest), Some(song))?;
    let tmp = root.join("applied.tmp");
    std::fs::write(&tmp, digest)
        .and_then(|_| std::fs::rename(tmp, root.join(device::APPLIED)))
        .map_err(|e| e.to_string())
}
