//! Musical positions stay in beats. Only the playback clock applies the speed.
use crate::{config, looper::LoopSettings};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Song positions and BPM always use quarter notes, independent of meter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeSignature {
    pub numerator: u8,
    pub denominator: u8,
    /// Length of an incomplete opening bar, in denominator notes.
    #[serde(default)]
    pub pickup: u8,
}

impl Default for TimeSignature {
    fn default() -> Self {
        Self {
            numerator: 4,
            denominator: 4,
            pickup: 0,
        }
    }
}

impl TimeSignature {
    pub const DENOMINATORS: [u8; 5] = [1, 2, 4, 8, 16];
    pub const MAX_NUMERATOR: u8 = 32;

    pub fn validate(self) -> Result<(), String> {
        if !(1..=Self::MAX_NUMERATOR).contains(&self.numerator) {
            return Err(format!(
                "Time signature needs 1–{} beats",
                Self::MAX_NUMERATOR
            ));
        }
        if !Self::DENOMINATORS.contains(&self.denominator) {
            let choices = Self::DENOMINATORS.map(|d| d.to_string()).join(", ");
            return Err(format!(
                "Choose a time signature denominator from {choices}"
            ));
        }
        if self.pickup >= self.numerator {
            return Err("Pickup must be shorter than a full bar".into());
        }
        Ok(())
    }

    pub fn unit(self) -> f64 {
        4. / f64::from(self.denominator)
    }

    /// One-based bar number, with zero reserved for the pickup.
    pub fn bar(self, beat: f64) -> u32 {
        let index = (beat / self.unit()) as u32;
        index
            .checked_sub(u32::from(self.pickup))
            .map_or(0, |n| n / u32::from(self.numerator) + 1)
    }

    pub fn downbeat(self, index: u32) -> bool {
        index
            .checked_sub(u32::from(self.pickup))
            .is_some_and(|n| n.is_multiple_of(u32::from(self.numerator)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_absolute_tempos_and_round_trips_fractional_beats() {
        let mut tempo = TempoMap::new(&[
            TempoChange {
                position_beats: 2.5,
                bpm: 60.0,
            },
            TempoChange {
                position_beats: 4.0,
                bpm: 150.0,
            },
        ]);
        for percent in [25, 80, 100, 125, 200] {
            tempo.set_percent(percent);
            for (beat, seconds) in [
                (0.0, 0.0),
                (2.5, 1.25),
                (3.0, 1.75),
                (4.0, 2.75),
                (6.5, 3.75),
            ] {
                let expected = seconds * 100.0 / f64::from(percent);
                assert!((tempo.seconds_at(beat, 120.0) - expected).abs() < 1e-9);
                assert!((tempo.beat_at(expected, 120.0) - beat).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn rejects_invalid_time_or_tempo_and_duplicate_changes() {
        let settings = LoopSettings::default();
        for (position_beats, bpm) in [
            (0.0, 90.0),
            (8.0, 90.0),
            (f64::NAN, 90.0),
            (1.0, 0.0),
            (1.0, 301.0),
        ] {
            assert!(
                TempoMap::validate(
                    &[TempoChange {
                        position_beats,
                        bpm
                    }],
                    settings
                )
                .is_err()
            );
        }
        let change = TempoChange {
            position_beats: 1.0,
            bpm: 100.0,
        };
        assert!(TempoMap::validate(&[change, change], settings).is_err());
    }
}
