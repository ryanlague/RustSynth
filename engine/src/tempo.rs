//! Musical positions stay in beats. Only the playback clock applies the speed.
use crate::{config, looper::LoopSettings};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct TempoChange {
    pub position_beats: f64,
    pub bpm: f64,
}

#[derive(Clone, Debug)]
pub struct TempoMap {
    changes: Arc<[TempoChange]>,
    percent: u8,
}

impl Default for TempoMap {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl TempoMap {
    pub fn changes(&self) -> &[TempoChange] {
        &self.changes
    }

    pub fn new(changes: &[TempoChange]) -> Self {
        Self {
            changes: changes.into(),
            percent: 100,
        }
    }

    pub fn validate(changes: &[TempoChange], settings: LoopSettings) -> Result<(), String> {
        if changes.len() > config::MAX_TEMPO_CHANGES {
            return Err(format!(
                "At most {} tempo changes are allowed",
                config::MAX_TEMPO_CHANGES
            ));
        }
        let mut previous = 0.0;
        for change in changes {
            if !(change.position_beats > previous
                && change.position_beats < f64::from(settings.beats))
            {
                return Err("Tempo changes must be strictly increasing, after beat zero and before the loop ends".into());
            }
            LoopSettings {
                bpm: change.bpm,
                ..settings
            }
            .validate()
            .map_err(|e| e.to_string())?;
            previous = change.position_beats;
        }
        Ok(())
    }

    pub fn set_percent(&mut self, percent: u8) {
        assert!(percent > 0);
        self.percent = percent;
    }

    pub fn percent(&self) -> u8 {
        self.percent
    }

    pub fn seconds_at(&self, beat: f64, mut bpm: f64) -> f64 {
        let mut start = 0.0;
        let mut seconds = 0.0;
        for change in self.changes.iter() {
            if beat <= change.position_beats {
                break;
            }
            seconds += (change.position_beats - start) * 60.0 / bpm;
            start = change.position_beats;
            bpm = change.bpm;
        }
        (seconds + (beat - start) * 60.0 / bpm) / (f64::from(self.percent()) / 100.0)
    }

    pub fn beat_at(&self, seconds: f64, mut bpm: f64) -> f64 {
        let mut remaining = seconds * (f64::from(self.percent()) / 100.0);
        let mut start = 0.0;
        for change in self.changes.iter() {
            let duration = (change.position_beats - start) * 60.0 / bpm;
            if remaining <= duration {
                break;
            }
            remaining -= duration;
            start = change.position_beats;
            bpm = change.bpm;
        }
        start + remaining * bpm / 60.0
    }

    pub fn sample_at(&self, beat: f64, bpm: f64, rate: u32) -> usize {
        (self.seconds_at(beat, bpm) * f64::from(rate)).round() as usize
    }

    pub fn length_samples(&self, settings: LoopSettings, rate: u32) -> usize {
        self.sample_at(f64::from(settings.beats), settings.bpm, rate)
            .max(1)
    }
}
