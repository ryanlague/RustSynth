use crate::{constants, envelope::Adsr};

#[derive(Clone)]
pub struct Note {
    pub frequency: f64,
    pub start_sec: f64,
    pub duration_sec: f64,
    pub amplitude: f64,
    pub velocity: crate::looper::Velocity,
    pub env: Adsr,
}

impl Note {
    /// Shift by whole octaves, keeping the result in MIDI range.
    pub fn frequency_for_pitch(pitch: u8, octave_shift: i8) -> f64 {
        let shifted_pitch = (i16::from(pitch)
            + i16::from(constants::SEMITONES_PER_OCTAVE) * i16::from(octave_shift))
        .clamp(0, i16::from(constants::MIDI_MAX_PITCH));
        constants::A4_FREQUENCY_HZ
            * 2.0_f64.powf(
                (f64::from(shifted_pitch) - f64::from(constants::MIDI_A4))
                    / f64::from(constants::SEMITONES_PER_OCTAVE),
            )
    }
}
