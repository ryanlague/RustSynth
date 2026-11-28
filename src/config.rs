//! Shared resource limits, audio conventions, and UI settings.
pub(crate) const LIVE_VOICES: usize = 4;
pub(crate) const MAX_RECORDED_EVENTS: usize = 1_024;

// Reserve a release for every possible held key, even when recording is full.
pub(crate) const RECORDING_CAPACITY: usize = MAX_RECORDED_EVENTS + NOTE_ID_COUNT;

// Number of distinct note identities, including zero (not MIDI pitch count).
pub(crate) const NOTE_ID_COUNT: usize = u8::MAX as usize + 1;
pub(crate) const LIVE_GLOBAL_AMPLITUDE: f64 = 0.25;
pub(crate) const LIVE_NOTE_AMPLITUDE: f64 = 0.5;
// UI placeholder until the audio device publishes its actual configuration.
pub(crate) const STATUS_FALLBACK_SAMPLE_RATE: u32 = 48_000;
pub(crate) const SCOPE_WINDOW_MS: usize = 25;
pub(crate) const SCOPE_DISPLAY_GAIN: f32 = 4.0;
pub(crate) const UI_REPAINT_INTERVAL_MS: u64 = 33;

// Pitch convention: twelve-tone equal temperament, MIDI A4 = 69 at 440 Hz.
pub(crate) const SEMITONES_PER_OCTAVE: u8 = 12;
pub(crate) const MIDI_A4: u8 = 69;
pub(crate) const A4_FREQUENCY_HZ: f64 = 440.0;
pub(crate) const MIDI_MAX_PITCH: u8 = 127;

// Shared editor/engine/project validation limits.
pub(crate) const MIN_BPM: f64 = 30.0;
pub(crate) const MAX_BPM: f64 = 300.0;
pub(crate) const MIN_LOOP_BEATS: u32 = 1;
pub(crate) const MAX_LOOP_BEATS: u32 = 64;
pub(crate) const MIN_OCTAVE_SHIFT: i8 = -3;
pub(crate) const MAX_OCTAVE_SHIFT: i8 = 3;
pub(crate) const MAX_ATTACK_SEC: f64 = 2.0;
pub(crate) const MAX_DECAY_SEC: f64 = 2.0;
pub(crate) const MAX_RELEASE_SEC: f64 = 3.0;

pub(crate) const PROJECT_FORMAT_VERSION: u32 = 2;
pub(crate) const MAX_PROJECT_FILE_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) const CLICK_DURATION_SEC: f64 = 0.015;
pub(crate) const CLICK_FREQUENCY_HZ: f64 = 1175.0;
pub(crate) const CLICK_ACCENT_FREQUENCY_HZ: f64 = 1760.0;
pub(crate) const CLICK_AMPLITUDE: f64 = 0.12;
pub(crate) const CLICK_ACCENT_AMPLITUDE: f64 = 0.16;

pub(crate) const MAX_PROJECT_SAMPLE_RATE: u32 = 384_000;
pub(crate) const MAX_SYNTH_NAME_BYTES: usize = 1_024;
