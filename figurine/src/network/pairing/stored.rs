//! Read the existing NetworkManager password file once per session.
use super::{PairingMechanism, WifiCredentials};
use engine::config::APP_NAME;
use std::{
    env, fs,
    io::{Error, Read, Result},
    path::{Path, PathBuf},
};

pub(in crate::network) const SECRET_PREFIX: &str = "802-11-wireless-security.psk:";
const MAX_PASSWORD_FILE_BYTES: u64 = 256;

pub(crate) struct StoredPairing;

impl PairingMechanism for StoredPairing {
    fn host(&mut self) -> Result<WifiCredentials> {
        Self::load()
    }

    fn join(&mut self) -> Result<WifiCredentials> {
        Self::load()
    }
}

impl StoredPairing {
    fn load() -> Result<WifiCredentials> {
        let ssid =
            env::var(APP_NAME.env_var("WIFI_SSID")).unwrap_or_else(|_| APP_NAME.display.into());
        let file_var = APP_NAME.env_var("WIFI_PASSWORD_FILE");
        let path = match env::var_os(&file_var) {
            Some(path) => PathBuf::from(path),
            None => {
                let home = env::var_os("HOME")
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| Error::other(format!("Set {file_var}")))?;
                PathBuf::from(home)
                    .join(".config")
                    .join(APP_NAME.slug)
                    .join("hotspot.passwd")
            }
        };
        Self::read(ssid, &path)
    }

    fn read(ssid: String, path: &Path) -> Result<WifiCredentials> {
        let contents = Self::read_password_file(path)?;
        let key = contents
            .strip_suffix("\r\n")
            .or_else(|| contents.strip_suffix('\n'))
            .unwrap_or(&contents)
            .strip_prefix(SECRET_PREFIX)
            .ok_or_else(|| Error::other("Expected one 802-11-wireless-security.psk entry"))?;
        WifiCredentials::new(ssid, key)
    }

    fn read_password_file(path: &Path) -> Result<String> {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        // Opening a FIFO would otherwise block before we could check its type.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(nix::libc::O_NONBLOCK);
        }
        let file = options
            .open(path)
            .map_err(|e| Error::new(e.kind(), format!("{}: {e}", path.display())))?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > MAX_PASSWORD_FILE_BYTES {
            return Err(Error::other(
                "Expected a small NetworkManager password file",
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err(Error::other(format!(
                    "Restrict {} to its owner with chmod 600",
                    path.display()
                )));
            }
        }
        // Bound the read even if the file grows after the metadata check.
        std::io::read_to_string(file.take(MAX_PASSWORD_FILE_BYTES + 1))
    }
}

#[cfg(all(test, unix))]
#[test]
fn credentials_require_a_private_single_entry_file() {
    use std::{
        io::Write,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    let path = env::temp_dir().join(format!(
        "{}-wifi-test-{}",
        APP_NAME.slug,
        uuid::Uuid::new_v4()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    writeln!(file, "{SECRET_PREFIX}short").unwrap();
    let read = || StoredPairing::read("Band".into(), &path);
    let error = read().err().unwrap();
    assert!(!error.to_string().contains("short"));
    file.set_len(0).unwrap();
    std::io::Seek::rewind(&mut file).unwrap();
    write!(file, "{SECRET_PREFIX}test passphrase\r\n").unwrap();
    assert_eq!(read().unwrap().password(), "test passphrase");
    file.set_permissions(fs::Permissions::from_mode(0o644))
        .unwrap();
    assert!(read().is_err());
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .unwrap();
    writeln!(file, "another entry").unwrap();
    assert!(read().is_err());
    fs::remove_file(path).unwrap();
}

#[cfg(all(test, unix))]
#[test]
fn a_password_path_pointing_to_a_pipe_is_rejected_without_waiting_for_a_writer() {
    let path = env::temp_dir().join(format!("{}-fifo-{}", APP_NAME.slug, uuid::Uuid::new_v4()));
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let result = StoredPairing::read("Band".into(), &path);
    fs::remove_file(path).unwrap();
    assert!(result.is_err());
}
