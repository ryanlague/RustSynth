/// Number of equal-tempered semitones in one octave, used for pitch conversion and octave shifts.
pub(crate) const SEMITONES_PER_OCTAVE: u8 = 12;
/// MIDI note number for the A4 tuning reference.
pub(crate) const MIDI_A4: u8 = 69;
/// Frequency in Hz assigned to A4 when converting MIDI pitches into oscillator frequencies.
pub(crate) const A4_FREQUENCY_HZ: f64 = 440.0;
/// Highest valid MIDI note number; zero is the lowest valid pitch.
pub(crate) const MIDI_MAX_PITCH: u8 = 127;
