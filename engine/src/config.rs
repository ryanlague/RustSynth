//! Shared resource limits, audio conventions, and UI settings.

/// Product name and the identifiers used by existing installations.
pub const APP_NAME: AppName = AppName {
    display: "RustSynth",
    slug: "rustsynth",
    env_prefix: "RUSTSYNTH",
};

pub struct AppName {
    /// Public name used in Studio and as the default hotspot SSID.
    pub display: &'static str,
    /// Lowercase name for configuration paths and temporary files.
    pub slug: &'static str,
    /// Prefix for environment variables, without the trailing underscore.
    pub env_prefix: &'static str,
}

impl AppName {
    pub fn env_var(&self, suffix: &str) -> String {
        format!("{}_{suffix}", self.env_prefix)
    }
}

// Live audio and voices

/// Default live-engine sample rate in Hz; devices use this rate when supported.
pub const LIVE_SAMPLE_RATE: u32 = 44_100;
/// Placeholder rate in Hz used by UI status until the engine publishes its actual rate.
pub const STATUS_FALLBACK_SAMPLE_RATE: u32 = LIVE_SAMPLE_RATE;
/// Voice pool per live synth or track. New notes steal a voice when full.
pub const LIVE_VOICES: usize = 8;
/// Maximum oscillator layers per voice. Only active layers generate samples.
pub const MAX_OSCILLATORS: usize = 16;
/// Maximum steps in a single vocal phrase.
pub const MAX_SYLLABLES: usize = 64;
/// Overall amplitude multiplier applied to live and loop-playback notes before mixer gains.
pub const LIVE_GLOBAL_AMPLITUDE: f64 = 0.25;
/// Default per-synth amplitude, applied to live voices and linked loop playback.
pub const LIVE_NOTE_AMPLITUDE: f64 = 0.5;
/// Highest synth amplitude before global gain.
pub const MAX_SYNTH_AMPLITUDE: f64 = 1.0;
/// Lowest allowed octave shift per synth.
pub const MIN_OCTAVE_SHIFT: i8 = -3;
/// Highest allowed octave shift per synth.
pub const MAX_OCTAVE_SHIFT: i8 = 3;

// Envelopes

/// Maximum editable or loadable envelope attack time, in seconds.
pub const MAX_ATTACK_SEC: f64 = 2.0;
/// Maximum editable or loadable envelope decay time, in seconds.
pub const MAX_DECAY_SEC: f64 = 2.0;
/// Maximum duration of the slower second decay in an ADDSR envelope.
pub const MAX_SECOND_DECAY_SEC: f64 = 10.0;
/// Maximum editable or loadable envelope release time, in seconds.
pub const MAX_RELEASE_SEC: f64 = 3.0;

// Note input and recording

/// Number of distinct u8 note identities, including zero.
pub const NOTE_ID_COUNT: usize = u8::MAX as usize + 1;
/// Maximum held notes across all input sources.
pub const MAX_HELD_INPUT_NOTES: usize = NOTE_ID_COUNT;
/// Maximum number of independently routed note inputs.
pub const MAX_INPUTS: usize = 4;
/// Maximum synth destinations connected to a single note input.
pub const MAX_SYNTHS_PER_INPUT: usize = 4;
/// Per-track recording limit for new presses. Releases still get recorded.
pub const MAX_RECORDED_EVENTS: usize = 1_024;
/// Reserved events per track, including enough extra slots to release every possible held key.
pub const RECORDING_CAPACITY: usize = MAX_RECORDED_EVENTS + NOTE_ID_COUNT;

// Song timing

/// Lowest allowed loop tempo, in beats per minute.
pub const MIN_BPM: f64 = 30.0;
/// Highest allowed loop tempo, in beats per minute.
pub const MAX_BPM: f64 = 300.0;
/// Minimum number of beats in one loop.
pub const MIN_LOOP_BEATS: u32 = 1;
/// Maximum number of beats in one loop.
pub const MAX_LOOP_BEATS: u32 = 256;
/// Maximum number of tempo changes per song, excluding the initial BPM.
pub const MAX_TEMPO_CHANGES: usize = 32;

// Metronome

/// Duration of each metronome click, in seconds.
pub const CLICK_DURATION_SEC: f64 = 0.015;
/// Oscillator frequency in Hz for ordinary metronome beats.
pub const CLICK_FREQUENCY_HZ: f64 = 1175.0;
/// Oscillator frequency in Hz for the accented first beat of each loop.
pub const CLICK_ACCENT_FREQUENCY_HZ: f64 = 1760.0;
/// Peak amplitude scale of ordinary metronome clicks, before mixer gains.
pub const CLICK_AMPLITUDE: f64 = 0.12;
/// Peak amplitude scale of the accented first-beat click, before mixer gains.
pub const CLICK_ACCENT_AMPLITUDE: f64 = 0.16;

// Storage and compatibility

/// Maximum players in a saved band or simulated ensemble.
pub const MAX_BAND_MEMBERS: usize = 8;
/// Maximum UTF-8 bytes in a library name used to generate a filename.
pub const MAX_LIBRARY_NAME_BYTES: usize = 64;
/// Maximum UTF-8 bytes in a character name.
pub const MAX_CHARACTER_NAME_BYTES: usize = 32;
/// Directory used to resolve project names relative to the working directory.
pub const PROJECT_DIRECTORY: &str = "data/songs";
/// Filename suffix shared by songs, mixer profiles, and library entries.
pub const PROJECT_FILE_SUFFIX: &str = ".json";
/// Track-owned instruments with optional recorded stems.
pub const SONG_FILE_VERSION: u32 = 4;
/// Live mixer snapshots and song transfers between players.
pub const PROJECT_FORMAT_VERSION: u32 = 2;
/// Up to 16 MiB of mono i16 samples per prepared player.
pub const MAX_STEM_FRAMES: u32 = 8 * 1024 * 1024;
/// Maximum project file size accepted before JSON parsing, in bytes.
pub const MAX_PROJECT_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Highest sample rate accepted in saved project metadata, in Hz.
pub const MAX_PROJECT_SAMPLE_RATE: u32 = 384_000;
/// Maximum UTF-8 bytes in an input, synth, instrument, or mixer bus name.
pub const MAX_SYNTH_NAME_BYTES: usize = 1_024;

// Mixer and meters

/// Default name for the main output bus.
pub const MAIN_OUTPUT_DEFAULT_LABEL: &str = "Main";
/// Maximum number of mono or stereo mixer buses; bus IDs run from one through this limit.
pub const MAX_MIXER_BUSES: usize = 8;
/// Maximum physical output channels supported by the mixer; hardware output numbers start at one.
pub const MAX_OUTPUT_CHANNELS: usize = 32;
/// Highest linear gain allowed on a bus or send; 1.0 is unity and 2.0 doubles amplitude.
pub const MAX_MIXER_GAIN: f32 = 2.0;
/// Slots for track IDs and synth IDs, including zero, plus the click.
pub const MIXER_SOURCE_COUNT: usize = 2 * NOTE_ID_COUNT + 1;
/// Maximum added delay in milliseconds for each mixer bus or physical audio output.
pub const MAX_AUDIO_DELAY_MS: f32 = 500.0;
/// Release time constant in seconds for live mixer level meters; does not affect audio.
pub const METER_RELEASE_SEC: f64 = 0.18;
/// Live meter amplitudes below this threshold are treated as silence.
pub const METER_SILENCE_LEVEL: f32 = 0.0001;

// Studio displays

/// Requested interval between UI refreshes, in milliseconds; independent of audio timing.
pub const UI_REPAINT_INTERVAL_MS: u64 = 33;
/// Length of audio history shown in one visualizer window, in milliseconds.
pub const SCOPE_WINDOW_MS: usize = 25;
/// Visual amplitude multiplier for the waveform display; does not change audio volume.
pub const SCOPE_DISPLAY_GAIN: f32 = 4.0;
/// Default height in UI points of a reusable oscilloscope display.
pub const SCOPE_DISPLAY_HEIGHT: f32 = 76.0;
/// Number of samples batched per source before a nonblocking oscilloscope history update.
pub const SCOPE_CAPTURE_BATCH: usize = 64;
/// Height in UI points of the live waveform shown on each synth card.
pub const SYNTH_SCOPE_HEIGHT: f32 = 64.0;

// Output devices and synchronization

/// Maximum buffered engine frames for each additional physical audio output.
pub const OUTPUT_BUFFER_FRAMES: usize = 8192;
/// Extra frames buffered to absorb scheduling jitter between audio devices.
pub const OUTPUT_BUFFER_TARGET: usize = 2048;
/// Preferred hardware callback size in frames, clamped to each device’s supported buffer range.
pub const OUTPUT_DEVICE_BUFFER_FRAMES: u32 = 1024;
/// Lowest editable requested hardware buffer size in audio settings, in frames.
pub const MIN_DEVICE_BUFFER_FRAMES: u32 = 64;
/// Highest editable requested hardware buffer size in audio settings, in frames.
pub const MAX_DEVICE_BUFFER_FRAMES: u32 = 4096;
/// Minimum bounded queue capacity per additional output device, in frames.
pub const MIN_OUTPUT_QUEUE_FRAMES: usize = 1024;
/// Maximum bounded queue capacity per additional output device, in frames.
pub const MAX_OUTPUT_QUEUE_FRAMES: usize = 16384;
/// Maximum fractional rate adjustment used to follow independent audio-device clocks.
pub const OUTPUT_DRIFT_LIMIT: f64 = 0.005;
/// Fractional correction strength per jitter-reserve-sized change in queue fill.
pub const OUTPUT_DRIFT_GAIN: f64 = 0.001;
/// Maximum Bluetooth connection handles retained by the optional macOS diagnostics monitor.
pub const MAX_BLUETOOTH_LINKS: usize = 16;

// These nonzero counts must fit the IDs and counters used by the engine.
const _: () = {
    assert!(MAX_INPUTS > 0 && MAX_INPUTS <= u8::MAX as usize);
    assert!(MAX_SYNTHS_PER_INPUT > 0 && MAX_SYNTHS_PER_INPUT <= u8::MAX as usize);
    assert!(MAX_OSCILLATORS > 0 && MAX_OSCILLATORS <= u8::MAX as usize);
    assert!(MAX_SYLLABLES > 0 && MAX_SYLLABLES <= u8::MAX as usize);
    assert!(MAX_BAND_MEMBERS > 0 && MAX_BAND_MEMBERS <= u8::MAX as usize);
    assert!(MAX_MIXER_BUSES > 0 && MAX_MIXER_BUSES <= u8::MAX as usize);
    assert!(MAX_OUTPUT_CHANNELS > 0 && MAX_OUTPUT_CHANNELS <= u8::MAX as usize);
};
