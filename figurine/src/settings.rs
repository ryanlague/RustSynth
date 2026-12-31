//! JSON file handling shared by device settings and mutable preferences.
use serde::{Serialize, de::DeserializeOwned};
use std::{fs, io, path::Path};

/// Include the path, offending field and JSON location in a launch error.
pub fn read<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    let bytes =
        fs::read(path).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    let mut json = serde_json::Deserializer::from_slice(&bytes);
    let invalid = |message: String| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {message}", path.display()),
        )
    };
    let value = serde_path_to_error::deserialize(&mut json).map_err(|e| invalid(e.to_string()))?;
    json.end().map_err(|e| invalid(e.to_string()))?;
    Ok(value)
}

pub fn optional<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match read(path) {
        Ok(settings) => Ok(Some(settings)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn save(path: &Path, data: &impl Serialize) -> io::Result<()> {
    write_atomic(path, data, |tmp| fs::rename(tmp, path))
}

/// Publish a complete migration only if another process hasn't already done so.
pub(crate) fn create(path: &Path, data: &impl Serialize) -> io::Result<()> {
    write_atomic(path, data, |tmp| {
        fs::hard_link(tmp, path)?;
        fs::remove_file(tmp)
    })
}

fn write_atomic(
    path: &Path,
    data: &impl Serialize,
    publish: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let write = || -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let result = fs::write(&tmp, serde_json::to_vec_pretty(data)?).and_then(|_| publish(&tmp));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    };
    write().map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

/// Compare paths before startup, including files that have yet to be created.
pub fn same_path(a: &Path, b: &Path) -> bool {
    fn resolved(path: &Path) -> std::path::PathBuf {
        if let Ok(real) = path.canonicalize() {
            return real;
        }
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
            && let Ok(dir) = parent.canonicalize()
        {
            return dir.join(name);
        }
        std::path::absolute(path).unwrap_or_else(|_| path.into())
    }
    a == b || resolved(a) == resolved(b)
}
