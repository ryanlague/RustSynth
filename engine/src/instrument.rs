use crate::{
    constants::{MIDI_MAX_PITCH, MIDI_PITCH_COUNT},
    instrument_type::{Family, InstrumentType, TrackRole},
    presets::InstrumentKind,
};

use serde::{Deserialize, Serialize};

/// Inclusive MIDI range routed to one drum component.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrumRange {
    pub first: u8,
    pub last: u8,
    pub kind: InstrumentKind,
    /// Optionally trigger a fixed pitch for every key in the range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_pitch: Option<u8>,
    #[serde(default = "full_gain")]
    pub gain: f32,
}

fn full_gain() -> f32 {
    1.0
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Instrument {
    pub id: u8,
    pub name: String,
    pub kind: InstrumentKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drum_map: Vec<DrumRange>,
}
impl Instrument {
    pub fn drum_kit(id: u8, name: String, drum_map: Vec<DrumRange>) -> Result<Self, String> {
        if drum_map.is_empty() {
            return Err("a drum kit needs at least one mapped note".into());
        }
        let instrument = Self {
            id,
            name,
            kind: InstrumentKind::Kick,
            drum_map,
        };
        instrument.validate_drum_map()?;
        Ok(instrument)
    }

    pub(crate) fn validate_drum_map(&self) -> Result<(), String> {
        if !self.drum_map.is_empty()
            && TrackRole::for_instrument(self.kind) != TrackRole::Percussion
        {
            return Err("a drum map needs a percussion instrument".into());
        }
        let mut mapped = [false; MIDI_PITCH_COUNT];
        for range in &self.drum_map {
            if !(0.0..=1.0).contains(&range.gain) {
                return Err("drum range gain must be between 0 and 1".into());
            }
            if range.first > range.last
                || range.last > MIDI_MAX_PITCH
                || range.play_pitch.is_some_and(|pitch| pitch > MIDI_MAX_PITCH)
            {
                return Err(
                    "drum ranges and trigger pitches must be valid MIDI notes (0–127)".into(),
                );
            }
            if TrackRole::for_instrument(range.kind) != TrackRole::Percussion {
                return Err("a drum range must map to a percussion component".into());
            }
            for pitch in range.first..=range.last {
                if std::mem::replace(&mut mapped[usize::from(pitch)], true) {
                    return Err(format!("overlapping drum ranges at MIDI note {pitch}"));
                }
            }
        }
        Ok(())
    }

    pub fn instrument_type(&self) -> InstrumentType {
        if self.drum_map.is_empty() {
            self.kind.instrument_type()
        } else {
            InstrumentType::new(Family::Percussion, &["drumset", "kit"])
        }
    }

    pub fn label(&self) -> String {
        let name = self.name.trim();
        if !name.is_empty() {
            name.to_owned()
        } else if self.drum_map.is_empty() {
            self.kind.preset().name
        } else {
            "Drum kit".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drum_map_can_cover_the_full_midi_range() {
        let mut range = DrumRange {
            first: 0,
            last: MIDI_MAX_PITCH,
            kind: InstrumentKind::Snare,
            play_pitch: Some(MIDI_MAX_PITCH),
            gain: 1.,
        };
        assert!(Instrument::drum_kit(1, "Kit".into(), vec![range]).is_ok());
        range.last += 1;
        assert!(Instrument::drum_kit(1, "Kit".into(), vec![range]).is_err());
    }

    #[test]
    fn a_drum_kit_rejects_overlapping_ranges_and_pitched_components() {
        let snare = DrumRange {
            first: 38,
            last: 40,
            kind: InstrumentKind::Snare,
            play_pitch: None,
            gain: 1.0,
        };
        let hat = DrumRange {
            first: 40,
            last: 42,
            kind: InstrumentKind::HiHat,
            ..snare
        };
        assert!(
            Instrument::drum_kit(1, "Kit".into(), vec![snare, hat])
                .err()
                .unwrap()
                .contains("overlapping")
        );
        let pitched = DrumRange {
            kind: InstrumentKind::Keys,
            ..snare
        };
        assert!(Instrument::drum_kit(1, "Kit".into(), vec![pitched]).is_err());
    }
}
