//! Device volume survives session changes. The audio thread reads only the target gain.
use crate::preferences::VolumeStore;
use protocol::volume::Levels;
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
};

const RAMP_MS: u32 = 10;

#[derive(Clone)]
pub struct Volume {
    settings: Arc<Mutex<Levels>>,
    store: Option<VolumeStore>,
    target: Arc<AtomicU32>,
}

impl Default for Volume {
    fn default() -> Self {
        Self::new(Levels::default(), None)
    }
}

impl Volume {
    pub(crate) fn new(levels: Levels, store: Option<VolumeStore>) -> Self {
        Self {
            settings: Arc::new(Mutex::new(levels)),
            store,
            target: Arc::new(AtomicU32::new(levels.gain().to_bits())),
        }
    }

    pub fn open(path: PathBuf) -> io::Result<Self> {
        let levels = VolumeStore::standalone(&path)?;
        Ok(Self::new(levels, Some(VolumeStore::Standalone(path))))
    }

    pub fn levels(&self) -> Levels {
        *self.settings.lock().unwrap()
    }

    pub(crate) fn apply(&self, levels: Levels) {
        let mut current = self.settings.lock().unwrap();
        if *current == levels {
            return;
        }
        *current = levels;
        self.target.store(levels.gain().to_bits(), Relaxed);
        if let Some(store) = &self.store
            && let Err(e) = store.save(levels)
        {
            log::error!("Volume applied but could not save settings: {e}");
        }
    }

    pub(crate) fn ramp(&self, rate: u32) -> Ramp {
        let gain = f32::from_bits(self.target.load(Relaxed));
        Ramp {
            target: self.target.clone(),
            gain,
            goal: gain,
            step: 0.,
            remaining: 0,
            frames: (rate.saturating_mul(RAMP_MS) / 1000).max(1),
        }
    }
}

/// A ten-millisecond linear ramp, shared by every channel in a frame.
pub(crate) struct Ramp {
    target: Arc<AtomicU32>,
    gain: f32,
    goal: f32,
    step: f32,
    remaining: u32,
    frames: u32,
}
impl Ramp {
    pub fn begin_block(&mut self, silent: bool) {
        let goal = f32::from_bits(self.target.load(Relaxed));
        if silent {
            self.goal = goal;
            self.gain = goal;
            self.remaining = 0;
        } else if goal != self.goal {
            self.goal = goal;
            self.step = (goal - self.gain) / self.frames as f32;
            self.remaining = self.frames;
        }
    }
    pub fn apply(&mut self, frame: &mut [f32]) {
        if self.remaining > 0 {
            self.remaining -= 1;
            self.gain = if self.remaining == 0 {
                self.goal
            } else {
                self.gain + self.step
            };
        }
        if self.gain != 1. {
            for sample in frame {
                *sample *= self.gain;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::volume::Level;

    fn muted() -> Levels {
        Levels {
            player: Level::new(0).unwrap(),
            ..Default::default()
        }
    }

    #[test]
    fn ramp_survives_block_boundaries_and_reverses_from_current_gain() {
        let volume = Volume::default();
        let mut ramp = volume.ramp(1000);
        volume.apply(muted());
        for _ in 0..5 {
            ramp.begin_block(false);
            ramp.apply(&mut [1.]);
        }
        assert!((ramp.gain - 0.5).abs() < 1e-6);
        volume.apply(Levels::default());
        ramp.begin_block(false);
        for i in 1..=10 {
            let mut frame = [1., -1.];
            ramp.apply(&mut frame);
            assert!((frame[0] - (0.5 + i as f32 * 0.05)).abs() < 1e-6);
            assert_eq!(frame[1], -frame[0]);
        }
        assert_eq!(ramp.gain, 1.);
        volume.apply(muted());
        ramp.begin_block(true);
        let mut frame = [1.];
        ramp.apply(&mut frame);
        assert_eq!(frame, [0.]);
    }

    #[test]
    fn saved_levels_load_before_audio_and_invalid_settings_fail() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let path = dir.join("volume.json");
        let volume = Volume::open(path.clone()).unwrap();
        assert_eq!(volume.levels(), Levels::default());
        volume.apply(muted());
        let loaded = Volume::open(path.clone()).unwrap();
        assert_eq!(loaded.ramp(44100).gain, 0.);
        std::fs::write(&path, r#"{"master":101,"limit":50,"player":0}"#).unwrap();
        assert!(Volume::open(path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
