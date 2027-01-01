//! Filesystem details shared by the typed storage modules.
use crate::config::{MAX_LIBRARY_NAME_BYTES, PROJECT_FILE_SUFFIX};
use serde::{Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};

static ROOT: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);
pub(super) fn set_root(root: Option<PathBuf>) -> Option<PathBuf> {
    std::mem::replace(&mut *ROOT.write().unwrap(), root)
}

pub(super) fn directory(dir: &str) -> PathBuf {
    if dir.starts_with("data/")
        && let Some(root) = ROOT.read().unwrap().as_ref()
    {
        return root.join(dir);
    }

    // Cargo runs each crate's tests from its own package directory.
    if dir.starts_with("data/")
        && !Path::new("data").exists()
        && Path::new("../Cargo.toml").is_file()
    {
        Path::new("..").join(dir)
    } else {
        PathBuf::from(dir)
    }
}

pub(super) fn filename(name: &str) -> Result<String, String> {
    let slug = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect::<String>();
    if name.is_empty()
        || name.trim() != name
        || name.len() > MAX_LIBRARY_NAME_BYTES
        || name.chars().any(char::is_control)
        || !slug.chars().any(char::is_alphanumeric)
    {
        return Err(format!(
            "Use a name of 1–{MAX_LIBRARY_NAME_BYTES} bytes containing a letter or number"
        ));
    }
    Ok(format!("{slug}{PROJECT_FILE_SUFFIX}"))
}

fn paths(dir: &str) -> Result<Vec<PathBuf>, String> {
    let dir = directory(dir);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path
            .file_name()
            .and_then(|f| f.to_str())
            .is_some_and(|f| f.ends_with(PROJECT_FILE_SUFFIX))
            && path.is_file()
        {
            paths.push(path);
        }
    }
    Ok(paths)
}

/// Studio can browse local filenames even when they are not valid session IDs.
pub(super) fn file_names(dir: &str) -> Result<Vec<String>, String> {
    let names = paths(dir)?.into_iter().filter_map(|path| {
        path.file_name()?
            .to_str()?
            .strip_suffix(PROJECT_FILE_SUFFIX)
            .map(str::to_owned)
    });
    Ok(super::sorted_names(names))
}

/// Only advertise entries that a remote request can address.
pub(super) fn names(dir: &str) -> Result<Vec<String>, String> {
    let mut ids = file_names(dir)?;
    ids.retain(|id| validate_id(id).is_ok());
    Ok(ids)
}

pub(super) fn read<T: DeserializeOwned>(dir: &str) -> Result<Vec<T>, String> {
    // Keep numeric handles deterministic even when directory order varies.
    let mut files = paths(dir)?;
    files.sort_unstable();
    files
        .into_iter()
        .map(|path| {
            let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let value: serde_json::Value =
                serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", path.display()))?;
            let name = value["name"]
                .as_str()
                .ok_or_else(|| format!("{} needs a name", path.display()))?;
            let expected = filename(name)?;
            if path.file_name() != Some(expected.as_ref()) {
                return Err(format!("{} should be named {expected}", path.display()));
            }
            serde_json::from_value(value).map_err(|e| format!("{}: {e}", path.display()))
        })
        .collect()
}

pub(super) fn save(dir: &str, name: &str, item: &impl Serialize) -> Result<(), String> {
    let path = directory(dir).join(filename(name)?);
    if path.exists() {
        let existing: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if existing["name"] != name {
            return Err(format!("Another item already uses {}", path.display()));
        }
    }
    let mut bytes = serde_json::to_vec_pretty(item).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    write_json_file(path.to_str().ok_or("Invalid file path")?, &bytes)
}

fn write_json_file(path: &str, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = std::path::Path::new(path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // Write beside the destination, then replace it only after a complete write.
    let temporary = format!("{path}.tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    use std::io::Write;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        if std::path::Path::new(path).exists() {
            std::fs::copy(path, format!("{path}.bak"))?;
        }
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|e| e.to_string())
}

/// Library IDs are bare names. Only local file dialogs may supply arbitrary paths.
pub(super) fn validate_id(id: &str) -> Result<(), String> {
    let component = Path::new(id);
    if id.len() > usize::from(u8::MAX)
        || component.file_name() != Some(component.as_os_str())
        || component.extension().is_some()
        || id.contains('\\')
        || id.chars().any(char::is_control)
    {
        return Err(format!(
            "Invalid file ID {id:?}. Use a bare name without a path or extension"
        ));
    }
    Ok(())
}

pub(super) fn named_path(dir: &str, id: &str) -> Result<String, String> {
    validate_id(id)?;
    Ok(default_path(dir, id))
}

/// Resolve a local filename stem using the same directory as the file picker.
pub(super) fn default_path(dir: &str, name: &str) -> String {
    format!("{}/{name}{PROJECT_FILE_SUFFIX}", directory(dir).display())
}

pub fn write(path: &str, item: &impl Serialize) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(item).map_err(|e| e.to_string())?;
    write_json_file(path, &data)
}

/// Check the size before deserializing a song or mixer chosen by the user.
pub(super) fn open(path: &str, kind: &str) -> Result<std::io::BufReader<std::fs::File>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let limit = crate::config::MAX_PROJECT_FILE_BYTES;
    if file.metadata().map_err(|e| e.to_string())?.len() > limit {
        return Err(format!("{kind} exceeds {limit} bytes"));
    }
    Ok(std::io::BufReader::new(file))
}
