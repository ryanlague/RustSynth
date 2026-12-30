/// Number of equal-tempered semitones in one octave, used for pitch conversion and octave shifts.
pub const SEMITONES_PER_OCTAVE: u8 = 12;
/// MIDI note number for the A4 tuning reference.
pub const MIDI_A4: u8 = 69;
/// Frequency in Hz assigned to A4 when converting MIDI pitches into oscillator frequencies.
pub const A4_FREQUENCY_HZ: f64 = 440.0;
/// Highest valid MIDI note number; zero is the lowest valid pitch.
pub const MIDI_MAX_PITCH: u8 = 127;
/// Number of MIDI pitches, including pitch zero.
pub const MIDI_PITCH_COUNT: usize = MIDI_MAX_PITCH as usize + 1;
/// MIDI pitch for middle C, the key-tracking reference.
pub const MIDI_MIDDLE_C: u8 = 60;
/// Middle C (MIDI 60 at A4 = 440 Hz), the unity reference for oscillator key tracking.
pub const MIDDLE_C_HZ: f64 = 261.625_565_300_598_6;
