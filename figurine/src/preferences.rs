//! Mutable device settings. CLI overrides never become saved network choices.
use crate::{
    settings::{create, optional, same_path, save},
    volume::Volume,
};
use protocol::volume::{BandVolume, Level, Levels};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

pub const DEFAULT_PREFERENCES_FILE: &str = ".figurine/preferences.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkMode {
    #[default]
    Existing,
    Hotspot,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PreferencesFile {
    #[serde(default)]
    network: NetworkMode,
    #[serde(default)]
    updates: device::Updates,
    #[serde(default)]
    volume: SavedVolume,
}

// Keep the on-disk percentages independent of the wire format.
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedVolume {
    #[serde(with = "percent")]
    master: Level,
    #[serde(with = "percent")]
    limit: Level,
    #[serde(with = "percent")]
    player: Level,
}

mod percent {
    use super::Level;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn deserialize<'de, D: Deserializer<'de>>(value: D) -> Result<Level, D::Error> {
        Level::new(u8::deserialize(value)?).map_err(serde::de::Error::custom)
    }

    pub fn serialize<S: Serializer>(value: &Level, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(value.percent())
    }
}

impl From<Levels> for SavedVolume {
    fn from(levels: Levels) -> Self {
        Self {
            master: levels.band.master,
            limit: levels.band.limit,
            player: levels.player,
        }
    }
}

impl From<SavedVolume> for Levels {
    fn from(volume: SavedVolume) -> Self {
        Self {
            band: BandVolume {
                master: volume.master,
                limit: volume.limit,
            },
            player: volume.player,
        }
    }
}

pub struct Preferences {
    pub network: NetworkMode,
    levels: Levels,
    store: VolumeStore,
    legacy: Option<PathBuf>,
}

impl Preferences {
    /// Resolve settings without writing anything, including during speaker checks.
    pub fn open(path: Option<PathBuf>, volume_file: Option<PathBuf>) -> io::Result<Self> {
        let path = path.unwrap_or_else(|| DEFAULT_PREFERENCES_FILE.into());
        let inherit =
            volume_file.is_none() && same_path(&path, Path::new(DEFAULT_PREFERENCES_FILE));
        Self::load(path, volume_file, inherit)
    }

    fn load(path: PathBuf, volume_file: Option<PathBuf>, inherit: bool) -> io::Result<Self> {
        let prefs = optional::<PreferencesFile>(&path)?;
        let network = prefs.as_ref().map(|p| p.network).unwrap_or_default();
        if let Some(file) = volume_file {
            if same_path(&file, &path) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--volume-file and preferences must be separate files",
                ));
            }
            return Ok(Self {
                network,
                levels: VolumeStore::standalone(&file)?,
                store: VolumeStore::Standalone(file),
                legacy: None,
            });
        }

        let old = path.with_file_name("volume.json");
        let mut legacy = None;
        let levels = if let Some(prefs) = prefs {
            prefs.volume.into()
        } else if inherit && let Some(volume) = optional::<SavedVolume>(&old)? {
            legacy = Some(old);
            volume.into()
        } else {
            Levels::default()
        };
        Ok(Self {
            network,
            levels,
            store: VolumeStore::Preferences(path),
            legacy,
        })
    }

    pub fn levels(&self) -> Levels {
        self.levels
    }

    /// Copy legacy levels only after launch options have passed validation.
    pub fn into_volume(self) -> io::Result<Volume> {
        if let (Some(old), VolumeStore::Preferences(path)) = (self.legacy, &self.store) {
            create(
                path,
                &PreferencesFile {
                    network: self.network,
                    volume: self.levels.into(),
                    ..Default::default()
                },
            )?;
            log::info!("Copied {} to {}", old.display(), path.display());
        }
        Ok(Volume::new(self.levels, Some(self.store)))
    }
}

#[derive(Clone)]
pub(crate) enum VolumeStore {
    Standalone(PathBuf),
    Preferences(PathBuf),
}

impl VolumeStore {
    pub fn standalone(path: &Path) -> io::Result<Levels> {
        Ok(optional::<SavedVolume>(path)?.unwrap_or_default().into())
    }

    pub fn save(&self, levels: Levels) -> io::Result<()> {
        let volume = SavedVolume::from(levels);
        match self {
            Self::Standalone(path) => save(path, &volume),
            Self::Preferences(path) => {
                // Preserve network changes made since startup.
                let mut prefs = optional::<PreferencesFile>(path)?.unwrap_or_default();
                prefs.volume = volume;
                save(path, &prefs)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn directory() -> PathBuf {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn migration_keeps_the_original_and_never_replaces_new_settings() {
        let dir = directory();
        let path = dir.join("preferences.json");
        let old = dir.join("volume.json");
        let original = r#"{"master":80,"limit":50,"player":60}"#;
        fs::write(&old, original).unwrap();
        let migrated = Preferences::load(path.clone(), None, true).unwrap();
        assert_eq!(migrated.network, NetworkMode::Existing);
        assert_eq!(migrated.levels().gain(), 0.3);
        assert!(!path.exists());
        migrated.into_volume().unwrap();
        assert!(path.exists());
        assert_eq!(fs::read_to_string(&old).unwrap(), original);
        fs::write(&old, "invalid").unwrap();
        assert_eq!(
            Preferences::load(path.clone(), None, true)
                .unwrap()
                .levels()
                .band
                .master
                .percent(),
            80
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn migration_cannot_clobber_preferences_created_during_startup() {
        let dir = directory();
        let path = dir.join("preferences.json");
        let old = dir.join("volume.json");
        fs::write(&old, r#"{"master":25,"limit":50,"player":60}"#).unwrap();
        let pending = Preferences::load(path.clone(), None, true).unwrap();
        let saved = r#"{"network":"hotspot"}"#;
        fs::write(&path, saved).unwrap();
        assert_eq!(
            pending.into_volume().err().unwrap().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), saved);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn explicit_preferences_ignore_the_legacy_file_and_reject_volume_aliases() {
        let dir = directory();
        fs::write(dir.join("volume.json"), "invalid").unwrap();
        let path = dir.join("preferences.json");
        let prefs = Preferences::open(Some(path.clone()), None).unwrap();
        assert_eq!(prefs.levels(), Levels::default());
        prefs.into_volume().unwrap();
        assert!(!path.exists());
        let alias = dir.join("nested/../preferences.json");
        fs::create_dir(dir.join("nested")).unwrap();
        let error = Preferences::open(Some(path), Some(alias)).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_preferences_do_not_fall_back_or_overwrite_settings() {
        let dir = directory();
        let path = dir.join("preferences.json");
        for data in [
            r#"{"network":"other"}"#,
            r#"{"character":"Wren"}"#,
            r#"{"volume":{"player":10}}"#,
            r#"{"volume":{"master":101,"limit":50,"player":70}}"#,
            r#"{"volume":{"master":30,"limit":50,"player":70,"other":0}}"#,
        ] {
            fs::write(&path, data).unwrap();
            assert!(Preferences::open(Some(path.clone()), None).is_err());
            assert!(
                VolumeStore::Preferences(path.clone())
                    .save(Levels::default())
                    .is_err()
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), data);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn independent_devices_keep_their_volume_and_latest_network_choice() {
        let dir = directory();
        let a = dir.join("a.json");
        let b = dir.join("b.json");
        let open = |path: &Path| Preferences::open(Some(path.into()), None).unwrap();
        let first = open(&a).into_volume().unwrap();
        let second = open(&b).into_volume().unwrap();
        fs::write(&a, r#"{"network":"hotspot","updates":{"software":false}}"#).unwrap();
        for (volume, percent) in [(first, 20), (second, 70)] {
            volume.apply(Levels {
                player: Level::new(percent).unwrap(),
                ..Default::default()
            });
        }
        let first = open(&a);
        assert!(
            !optional::<PreferencesFile>(&a)
                .unwrap()
                .unwrap()
                .updates
                .software
        );
        assert_eq!(first.network, NetworkMode::Hotspot);
        assert_eq!(first.levels().player.percent(), 20);
        assert_eq!(open(&b).levels().player.percent(), 70);
        let standalone = Preferences::open(Some(a.clone()), Some(dir.join("custom.json"))).unwrap();
        standalone.into_volume().unwrap().apply(Levels {
            player: Level::new(5).unwrap(),
            ..Default::default()
        });
        assert_eq!(open(&a).levels().player.percent(), 20);
        assert_eq!(
            Volume::open(dir.join("custom.json"))
                .unwrap()
                .levels()
                .player
                .percent(),
            5
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
