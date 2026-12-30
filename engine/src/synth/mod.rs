mod articulation;
mod resonance;
use crate::oscillator::{LayerTap, OscillatorBank};
pub use crate::syllable::{Articulation, Consonant};
use crate::{envelope::Adsr, note::Note, voice::Voice, waveform::Waveform};
pub(crate) use articulation::{Onset, OnsetSettings, VoiceSample};
pub(crate) use resonance::Vowels;
pub use resonance::{Formant, Formants};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum VoiceMode {
    Polyphonic,
    Monophonic,
    Legato,
}

impl VoiceMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Polyphonic => "Polyphonic",
            Self::Monophonic => "Monophonic",
            Self::Legato => "Legato",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ToneFilter {
    #[default]
    Off,
    LowPass(f64),
    HighPass(f64),
}

impl ToneFilter {
    /// Accepted cutoff frequencies for low-pass and high-pass filters.
    pub const CUTOFF_HZ: std::ops::RangeInclusive<f64> = 20.0..=20_000.0;

    pub fn validate(self) -> Result<(), String> {
        match self {
            Self::LowPass(hz) | Self::HighPass(hz) if !Self::CUTOFF_HZ.contains(&hz) => {
                Err(format!(
                    "Filter cutoff must be between {} and {} Hz",
                    Self::CUTOFF_HZ.start(),
                    Self::CUTOFF_HZ.end()
                ))
            }
            _ => Ok(()),
        }
    }
}

#[derive(Default)]
struct Tone {
    filter: ToneFilter,
    rate: u32,
    coefficient: f64,
    low: f64,
}

impl Tone {
    fn process(&mut self, sample: f64, rate: u32) -> f64 {
        let (hz, high) = match self.filter {
            ToneFilter::Off => return sample,
            ToneFilter::LowPass(hz) => (hz, false),
            ToneFilter::HighPass(hz) => (hz, true),
        };
        if rate != self.rate {
            self.rate = rate;
            self.coefficient = 1.0 - (-std::f64::consts::TAU * hz / f64::from(rate)).exp();
        }
        self.low += self.coefficient * (sample - self.low);
        if high { sample - self.low } else { self.low }
    }
}

/// Per-note sound, optionally overridden by a mapped drum component.
#[derive(Clone, Copy)]
pub(crate) struct VoiceSettings {
    pub oscillators: OscillatorBank,
    pub env: Adsr,
}

pub(crate) struct LiveKey {
    pub syllable: Option<Formants>,
    pub id: u16,
    pub frequency: f64,
    pub amplitude: f64,
    pub velocity: crate::looper::Velocity,
}

struct LiveNote {
    syllable: Option<Formants>,
    id: u16,
    note: Note,
    voice_index: usize,
}

/// One spare voice lets a mono note finish without delaying its replacement.
struct RetriggerFade {
    outgoing: Voice,
    remaining: u32,
    length: u32,
    last_mix: VoiceSample,
    interrupted: Option<VoiceSample>,
}

impl RetriggerFade {
    const DURATION_SEC: f64 = 0.020;

    fn new(bank: OscillatorBank) -> Self {
        Self {
            outgoing: Voice::new(bank),
            remaining: 0,
            length: 0,
            last_mix: VoiceSample::default(),
            interrupted: None,
        }
    }

    fn begin(&mut self, voice: &mut Voice, sample_rate: u32) {
        if !voice.has_started() {
            return;
        }
        // A second interruption during the fade starts from the last audible mix.
        // This bounds the cost even when several keys arrive almost together.
        self.interrupted = (self.remaining > 0).then_some(self.last_mix);
        if self.interrupted.is_none() {
            std::mem::swap(voice, &mut self.outgoing);
            voice.copy_oscillators(&self.outgoing);
        }
        self.length = (f64::from(sample_rate) * Self::DURATION_SEC)
            .round()
            .max(1.0) as u32;
        self.remaining = self.length;
    }

    fn blend(
        &mut self,
        voice: &mut Voice,
        sample_rate: u32,
        tap: &mut impl LayerTap,
        settings: Option<&OnsetSettings>,
    ) -> VoiceSample {
        let weight = f64::from(self.remaining) / f64::from(self.length);
        let incoming = voice.render(sample_rate, 1. - weight, tap, settings);
        self.remaining -= 1;
        let outgoing = self
            .interrupted
            .unwrap_or_else(|| self.outgoing.render(sample_rate, weight, tap, settings));
        self.last_mix = outgoing.blend(incoming, weight);
        self.last_mix
    }
}

pub struct Synth {
    tone: Tone,
    body: resonance::Body,
    formants: resonance::Vowels,
    onset: Option<OnsetSettings>,
    fade: RetriggerFade,
    voices: Vec<Voice>,
    next_voice: usize,
    mode: VoiceMode,
    held_notes: Vec<Note>,
    live_notes: Vec<LiveNote>,
    sound: VoiceSettings,
    voice_limit_reached: bool,
    audio_error: Option<crate::audio_error::AudioError>,
}

impl Synth {
    pub fn new(voice_count: usize, bank: impl Into<OscillatorBank>, mode: VoiceMode) -> Self {
        let bank = bank.into();
        assert!(voice_count > 0, "Synth needs at least one voice");

        let mut voices = Vec::with_capacity(voice_count);

        for _ in 0..voice_count {
            voices.push(Voice::new(bank))
        }

        Self {
            tone: Tone::default(),
            body: Default::default(),
            formants: Default::default(),
            onset: None,
            fade: RetriggerFade::new(bank),
            voices,
            next_voice: 0,
            mode,
            held_notes: Vec::new(),
            live_notes: Vec::with_capacity(crate::config::NOTE_ID_COUNT),
            sound: VoiceSettings {
                env: Adsr::default(),
                oscillators: bank,
            },
            voice_limit_reached: false,
            audio_error: None,
        }
    }

    pub fn set_tone(&mut self, filter: ToneFilter, body_resonance: u8, formants: Option<Formants>) {
        for voice in &mut self.voices {
            voice.set_syllable(None);
        }
        self.fade.outgoing.set_syllable(None);
        for held in &mut self.live_notes {
            held.syllable = None;
        }
        self.configure_tone(filter, body_resonance, formants);
    }

    /// Each voice in a phrase keeps its own vowel until its release ends.
    pub(crate) fn set_phrase_tone(&mut self, filter: ToneFilter, body_resonance: u8) {
        self.configure_tone(filter, body_resonance, None);
    }

    fn configure_tone(
        &mut self,
        filter: ToneFilter,
        body_resonance: u8,
        formants: Option<Formants>,
    ) {
        self.onset = formants.and_then(OnsetSettings::from_formants);
        self.formants.set_formants(formants);
        self.body.set_amount(body_resonance);
        self.set_filter(filter);
    }

    pub fn set_filter(&mut self, filter: ToneFilter) {
        if self.tone.filter != filter {
            self.tone = Tone {
                filter,
                ..Default::default()
            };
        }
    }

    pub fn set_waveform(&mut self, waveform: Waveform) {
        let mut bank = self.sound.oscillators;
        bank.set_first_waveform(waveform);
        self.set_oscillators(bank);
    }

    pub fn set_oscillators(&mut self, bank: OscillatorBank) {
        if self.sound.oscillators == bank {
            return;
        }
        // Muting every layer in Studio must also silence the shared effects.
        if bank
            .active()
            .iter()
            .all(|layer| layer.preview_muted || layer.level == 0.)
        {
            self.tone.low = 0.;
            self.body.reset();
            self.formants.reset();
            self.fade.remaining = 0;
            for voice in &mut self.voices {
                voice.reset_onset();
            }
        }
        self.sound.oscillators = bank;
        for voice in &mut self.voices {
            voice.set_oscillators(bank);
        }
    }

    pub fn set_envelope(&mut self, env: Adsr) {
        self.sound.env = env;
    }

    /// Sound design can reshape notes already playing. Normal performance edits
    /// keep the envelope captured at note-on.
    pub fn set_preview_envelope(&mut self, env: Adsr) {
        self.set_envelope(env);
        for voice in &mut self.voices {
            voice.set_envelope(env);
        }
        for held in &mut self.live_notes {
            held.note.env = env;
        }
    }

    /// Retune the base frequency used for a Sound Designer audition.
    pub fn retune_preview_note(&mut self, frequency: f64, sample_rate: u32) {
        if self.validate_audio(frequency, sample_rate)
            && let [voice] = self.voices.as_mut_slice()
        {
            voice.set_frequency(frequency);
        }
    }

    pub(crate) fn voice_mode(&self) -> VoiceMode {
        self.mode
    }

    pub fn set_voice_mode(&mut self, mode: VoiceMode, sample_rate: u32) {
        if self.mode != mode {
            self.all_notes_off(sample_rate);
            self.held_notes.clear();
            self.next_voice = 0;
            self.mode = mode;
        }
    }

    #[cfg(test)]
    pub(crate) fn active_voice_count(&self) -> usize {
        self.voices.iter().filter(|v| v.active).count()
    }

    pub fn is_active(&self) -> bool {
        self.body.is_active()
            || self.formants.is_active()
            || self.fade.remaining > 0
            || self.voices.iter().any(|voice| voice.active)
    }

    pub fn envelope(&self) -> Adsr {
        self.sound.env
    }

    fn allocate_voice(&mut self) -> usize {
        match self.mode {
            VoiceMode::Monophonic | VoiceMode::Legato => 0,
            VoiceMode::Polyphonic => {
                let count = self.voices.len();
                let mut selected = self.next_voice;

                for offset in 0..count {
                    let idx = (self.next_voice + offset) % count;

                    if !self.voices[idx].active {
                        selected = idx;
                        break;
                    }
                }

                if self.voices[selected].active {
                    self.voice_limit_reached = true;
                }
                self.next_voice = (selected + 1) % count;
                selected
            }
        }
    }

    fn prepare_voice(&mut self, index: usize, keep_envelope: bool, sample_rate: u32) -> &mut Voice {
        let voice = &mut self.voices[index];
        if self.mode != VoiceMode::Polyphonic && !keep_envelope {
            self.fade.begin(voice, sample_rate);
        }
        voice
    }

    pub fn play_note(&mut self, note: &Note, global_amplitude: f64, sample_rate: u32) {
        if !self.validate_audio(note.frequency, sample_rate) {
            return;
        }
        let keep_envelope = matches!(self.mode, VoiceMode::Legato) && !self.held_notes.is_empty();

        match self.mode {
            VoiceMode::Monophonic | VoiceMode::Legato => {
                self.held_notes.push(note.clone());
            }
            VoiceMode::Polyphonic => {}
        }
        let voice_idx = self.allocate_voice();
        let voice = self.prepare_voice(voice_idx, keep_envelope, sample_rate);

        if keep_envelope {
            voice.transition(note, global_amplitude, sample_rate)
        } else {
            voice.start(note, global_amplitude);
        }
    }

    pub fn note_on(
        &mut self,
        id: u16,
        frequency: f64,
        amplitude: f64,
        global_amplitude: f64,
        sample_rate: u32,
    ) {
        self.start_live_note(
            LiveKey {
                syllable: None,
                id,
                frequency,
                amplitude,
                velocity: Default::default(),
            },
            global_amplitude,
            sample_rate,
            None,
        );
    }

    pub(crate) fn start_live_note(
        &mut self,
        key: LiveKey,
        global_amplitude: f64,
        sample_rate: u32,
        component: Option<VoiceSettings>,
    ) {
        let LiveKey {
            syllable,
            id,
            frequency,
            amplitude,
            velocity,
        } = key;
        if !self.validate_audio(frequency, sample_rate) {
            return;
        }
        if self.live_notes.iter().any(|held| held.id == id) {
            return;
        }

        // Each live press remembers the setting at note-on, including when
        // it is later resumed by monophonic last-note priority.
        let sound = component.unwrap_or(self.sound);
        let note = Note {
            frequency,
            start_sec: 0.0,
            duration_sec: 0.0,
            amplitude,
            velocity,
            env: sound.env,
        };

        let keep_envelope = matches!(self.mode, VoiceMode::Legato) && !self.live_notes.is_empty();
        let voice_index = self.allocate_voice();

        if matches!(self.mode, VoiceMode::Polyphonic) {
            self.live_notes
                .retain(|held| held.voice_index != voice_index);
        }

        let voice = self.prepare_voice(voice_index, keep_envelope, sample_rate);
        voice.set_oscillators(sound.oscillators);

        if keep_envelope {
            voice.transition_held(&note, global_amplitude, sample_rate);
        } else {
            voice.start_held(&note, global_amplitude);
        }

        voice.set_syllable(syllable);
        self.live_notes.push(LiveNote {
            syllable,
            id,
            note,
            voice_index,
        });
    }

    /// Adjust a held key without resetting its phase or envelope.
    pub(crate) fn set_held_velocity(
        &mut self,
        id: u16,
        velocity: crate::looper::Velocity,
        global_amplitude: f64,
    ) {
        let Some(i) = self.live_notes.iter().position(|n| n.id == id) else {
            return;
        };
        let sounding = self.mode == VoiceMode::Polyphonic || i + 1 == self.live_notes.len();
        let held = &mut self.live_notes[i];
        held.note.velocity = velocity;
        if sounding {
            self.voices[held.voice_index].set_dynamics(&held.note, global_amplitude);
        }
    }

    pub fn note_off(&mut self, id: u16, global_amplitude: f64, sample_rate: u32) {
        let Some(index) = self.live_notes.iter().position(|held| held.id == id) else {
            return;
        };

        let was_latest = index == self.live_notes.len() - 1;
        let released = self.live_notes.remove(index);

        match self.mode {
            VoiceMode::Polyphonic => {
                self.voices[released.voice_index].release(sample_rate);
            }
            VoiceMode::Monophonic | VoiceMode::Legato => {
                if !was_latest {
                    return;
                }

                if let Some(held) = self.live_notes.last() {
                    let voice = &mut self.voices[0];
                    if matches!(self.mode, VoiceMode::Legato) {
                        voice.transition_held(&held.note, global_amplitude, sample_rate);
                    } else {
                        self.fade.begin(voice, sample_rate);
                        voice.start_held(&held.note, global_amplitude);
                    }
                    voice.set_syllable(held.syllable);
                } else {
                    self.voices[0].release(sample_rate);
                }
            }
        }
    }

    /// Last rejected audio parameter, retained until explicitly cleared.
    pub fn audio_error(&self) -> Option<crate::audio_error::AudioError> {
        self.audio_error
            .or_else(|| self.voices.iter().find_map(|voice| voice.audio_error))
            .or(self.fade.outgoing.audio_error)
    }

    pub fn clear_audio_error(&mut self) {
        self.audio_error = None;
        self.fade.outgoing.audio_error = None;
        for voice in &mut self.voices {
            voice.audio_error = None;
        }
    }

    fn validate_audio(&mut self, frequency: f64, sample_rate: u32) -> bool {
        match crate::audio_error::AudioError::validate(frequency, sample_rate) {
            Ok(()) => true,
            Err(error) => {
                self.audio_error = Some(error);
                false
            }
        }
    }

    pub fn voice_limit_reached(&self) -> bool {
        self.voice_limit_reached
    }

    pub fn clear_voice_limit_warning(&mut self) {
        self.voice_limit_reached = false;
    }

    pub fn all_notes_off(&mut self, sample_rate: u32) {
        self.live_notes.clear();
        for voice in &mut self.voices {
            voice.release(sample_rate);
        }
    }

    fn remove_ended_note(&mut self, time: f64) -> bool {
        let latest_ended = match self.held_notes.last() {
            Some(note) => time >= note.start_sec + note.duration_sec,
            None => false,
        };

        self.held_notes
            .retain(|note| time < note.start_sec + note.duration_sec);

        latest_ended
    }

    pub fn update_held_notes(&mut self, time: f64, global_amplitude: f64, sample_rate: u32) {
        if !self.remove_ended_note(time) {
            return;
        }

        if let Some(note) = self.held_notes.last() {
            let mut resumed_note = note.clone();

            resumed_note.duration_sec = note.start_sec + note.duration_sec - time;

            match self.mode {
                VoiceMode::Legato => {
                    self.voices[0].transition(&resumed_note, global_amplitude, sample_rate)
                }
                VoiceMode::Monophonic => {
                    self.fade.begin(&mut self.voices[0], sample_rate);
                    self.voices[0].start(&resumed_note, global_amplitude);
                }
                VoiceMode::Polyphonic => {}
            }
        }
    }

    pub fn next_sample(&mut self, sample_rate: u32) -> f64 {
        self.next_sample_with_layers(sample_rate, &mut ())
    }

    pub fn next_sample_with_layers(&mut self, sample_rate: u32, tap: &mut impl LayerTap) -> f64 {
        if sample_rate == 0 {
            self.audio_error = Some(crate::audio_error::AudioError::InvalidSampleRate);
            return 0.0;
        }
        let (first, rest) = self.voices.split_first_mut().expect("at least one voice");
        let settings = self.onset.as_ref();
        let mut mixed_sample = if self.fade.remaining > 0 {
            self.fade.blend(first, sample_rate, tap, settings)
        } else {
            first.render(sample_rate, 1., tap, settings)
        };
        for voice in rest {
            mixed_sample.add(voice.render(sample_rate, 1., tap, settings));
        }
        let filtered = self.tone.process(mixed_sample.source, sample_rate);
        let shaped = self.formants.process(filtered, sample_rate);
        self.body.process(shaped + mixed_sample.onset, sample_rate)
    }

    pub fn lowest_oscillator(&self) -> Option<(f64, f64)> {
        self.voices
            .iter()
            .filter_map(Voice::oscillator_position)
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    #[cfg(test)]
    pub fn scope_trigger(&self, sample_rate: u32) -> bool {
        self.lowest_oscillator().is_some_and(|(frequency, phase)| {
            phase < std::f64::consts::TAU * frequency / f64::from(sample_rate)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;

    #[test]
    fn both_filters_accept_only_finite_cutoffs_in_range() {
        let (min, max) = ToneFilter::CUTOFF_HZ.into_inner();
        for filter in [ToneFilter::LowPass, ToneFilter::HighPass] {
            assert!(filter(min).validate().is_ok());
            assert!(filter(max).validate().is_ok());
            for hz in [min - 1., max + 1., f64::NAN, f64::INFINITY] {
                assert!(filter(hz).validate().is_err());
            }
        }
    }

    #[test]
    fn removing_vocals_clears_held_syllables_even_when_returning_to_a_previous_key() {
        let mut synth = Synth::new(1, Waveform::Sine, VoiceMode::Monophonic);
        let mut dry = Synth::new(1, Waveform::Sine, VoiceMode::Monophonic);
        for id in [1, 2] {
            let frequency = 220. * f64::from(id);
            synth.start_live_note(
                LiveKey {
                    syllable: Some(Formants::default()),
                    id,
                    frequency,
                    amplitude: 1.,
                    velocity: Default::default(),
                },
                1.,
                44100,
                None,
            );
            dry.note_on(id, frequency, 1., 1., 44100);
        }
        synth.set_tone(ToneFilter::Off, 0, None);
        for id in [2, 1] {
            for _ in 0..2048 {
                assert_eq!(synth.next_sample(44100), dry.next_sample(44100));
            }
            synth.note_off(id, 1., 44100);
            dry.note_off(id, 1., 44100);
        }
    }

    #[test]
    fn overlapping_vowels_keep_their_own_filter_during_release() {
        use crate::syllable::Vowel;
        let build = || Synth::new(2, Waveform::Sawtooth, VoiceMode::Polyphonic);
        let (mut duo, mut a, mut b) = (build(), build(), build());
        let start = |synth: &mut Synth, id, vowel: Vowel| {
            let mut f = Formants::default();
            f.bands = vowel.bands(f.bands);
            synth.start_live_note(
                LiveKey {
                    syllable: Some(f),
                    id,
                    frequency: 220. * f64::from(id),
                    amplitude: 0.5,
                    velocity: Default::default(),
                },
                1.,
                44100,
                None,
            );
        };
        let mut tail = 0.;
        for i in 0..12000 {
            if i == 0 {
                start(&mut duo, 1, Vowel::Ah);
                start(&mut a, 1, Vowel::Ah);
            }
            if i == 5000 {
                start(&mut duo, 2, Vowel::Oo);
                start(&mut b, 2, Vowel::Oo);
            }
            if i == 7000 {
                duo.note_off(1, 1., 44100);
                a.note_off(1, 1., 44100);
            }
            let first = a.next_sample(44100);
            if i > 7000 {
                tail += first.abs();
            }
            assert!((duo.next_sample(44100) - first - b.next_sample(44100)).abs() < 1e-10);
        }
        assert!(tail > 0.);
    }

    #[test]
    fn invalid_notes_do_not_steal_or_poison_an_existing_voice() {
        use crate::audio_error::AudioError;
        let mut synth = Synth::new(1, Waveform::Sine, VoiceMode::Polyphonic);
        let mut reference = Synth::new(1, Waveform::Sine, VoiceMode::Polyphonic);
        synth.note_on(1, 440.0, 0.5, 0.25, 48_000);
        reference.note_on(1, 440.0, 0.5, 0.25, 48_000);
        for frequency in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            synth.note_on(2, frequency, 0.5, 0.25, 48_000);
            assert_eq!(synth.audio_error(), Some(AudioError::InvalidFrequency));
        }
        let invalid_note = Note {
            frequency: f64::NAN,
            start_sec: 0.0,
            duration_sec: 1.0,
            amplitude: 0.5,
            velocity: Default::default(),
            env: Adsr::default(),
        };
        synth.play_note(&invalid_note, 0.25, 48_000);
        synth.note_on(2, 880.0, 0.5, 0.25, 0);
        assert_eq!(synth.audio_error(), Some(AudioError::InvalidSampleRate));
        assert_eq!(synth.next_sample(0), 0.0);
        assert!(!synth.voice_limit_reached());
        for _ in 0..100 {
            assert_eq!(synth.next_sample(48_000), reference.next_sample(48_000));
        }
        synth.clear_audio_error();
        assert_eq!(synth.audio_error(), None);
    }

    use crate::demo::demo_1;

    #[test]
    fn polyphonic_voice_stealing_sets_a_visible_limit_flag() {
        let mut synth = Synth::new(config::LIVE_VOICES, Waveform::Sine, VoiceMode::Polyphonic);
        for id in 0..config::LIVE_VOICES as u16 {
            synth.note_on(id, 440.0, 0.5, 0.25, 48000);
        }
        assert!(!synth.voice_limit_reached());
        synth.note_on(config::LIVE_VOICES as u16, 660.0, 0.5, 0.25, 48000);
        assert!(synth.voice_limit_reached());
        synth.all_notes_off(48000);
        assert!(synth.voice_limit_reached());
        synth.clear_voice_limit_warning();
        assert!(!synth.voice_limit_reached());
    }

    #[test]
    fn live_notes_hold_until_release_in_all_modes() {
        let note = demo_1().remove(0);
        let sample_rate = 1_000;
        for mode in [
            VoiceMode::Polyphonic,
            VoiceMode::Monophonic,
            VoiceMode::Legato,
        ] {
            let mut synth = Synth::new(2, Waveform::Sine, mode);
            synth.note_on(1, note.frequency, note.amplitude, 0.25, sample_rate);
            for _ in 0..4_000 {
                synth.next_sample(sample_rate);
            }
            assert!(synth.voices[0].active);
            synth.note_off(1, 0.25, sample_rate);
            assert!(synth.voices[0].active);
            for _ in 0..210 {
                synth.next_sample(sample_rate);
            }
            assert!(!synth.voices[0].active);
        }
    }

    #[test]
    fn releasing_stolen_note_does_not_release_its_replacement() {
        let notes = demo_1();
        let mut synth = Synth::new(1, Waveform::Sine, VoiceMode::Polyphonic);
        synth.note_on(1, notes[0].frequency, notes[0].amplitude, 0.25, 1_000);
        synth.note_on(2, notes[1].frequency, notes[1].amplitude, 0.25, 1_000);
        synth.note_off(1, 0.25, 1_000);
        for _ in 0..2_000 {
            synth.next_sample(1_000);
        }
        assert!(synth.voices[0].active);
        synth.note_off(2, 0.25, 1_000);
        for _ in 0..210 {
            synth.next_sample(1_000);
        }
        assert!(!synth.voices[0].active);
    }

    fn expected_fade_frames(rate: u32) -> u32 {
        (f64::from(rate) * RetriggerFade::DURATION_SEC)
            .round()
            .max(1.0) as u32
    }

    fn check_handoff(synth: &mut Synth, expected: &mut Voice, note: &Note, samples: u32) {
        let mut elapsed = 0;
        if synth.mode == VoiceMode::Legato {
            expected.transition_held(note, 0.25, 1_000);
        } else {
            let mut old = std::mem::replace(expected, Voice::new(Waveform::Sine));
            expected.start_held(note, 0.25);
            elapsed = expected_fade_frames(1_000);
            for remaining in (1..=elapsed).rev() {
                let weight = f64::from(remaining) / f64::from(elapsed);
                let mixed =
                    old.next_sample(1_000) * weight + expected.next_sample(1_000) * (1.0 - weight);
                assert_eq!(synth.next_sample(1_000), mixed);
            }
        }
        for _ in elapsed..samples {
            assert_eq!(synth.next_sample(1_000), expected.next_sample(1_000));
        }
    }

    #[test]
    fn interrupted_release_fades_at_the_device_sample_rate() {
        for rate in [44_100, 48_000, 96_000] {
            for mode in [VoiceMode::Monophonic, VoiceMode::Legato] {
                let mut synth = Synth::new(1, Waveform::Square, mode);
                let release_sec = 0.2;
                synth.set_envelope(Adsr::new(0.0, 0.0, 1.0, release_sec));
                synth.note_on(1, 40.0, 1.0, 1.0, rate);
                synth.next_sample(rate);
                synth.note_off(1, 1.0, rate);
                synth.next_sample(rate);
                synth.note_on(2, 60.0, 0.0, 1.0, rate);
                let frames = expected_fade_frames(rate);
                for frame in 0..frames {
                    // The outgoing note was released one sample before the fade.
                    let release = 1.0 - f64::from(frame + 1) / (release_sec * f64::from(rate));
                    let weight = 1.0 - f64::from(frame) / f64::from(frames);
                    let level = synth.next_sample(rate).abs();
                    assert!((level - release.max(0.0) * weight).abs() < 1e-12);
                }
                assert_eq!(synth.next_sample(rate), 0.0);
            }
        }
    }

    #[test]
    fn rapid_retriggers_continue_from_the_audible_mix() {
        let mut synth = Synth::new(1, Waveform::Square, VoiceMode::Monophonic);
        synth.set_envelope(Adsr::new(0.0, 0.0, 1.0, 0.1));
        synth.note_on(1, 100.0, 1.0, 1.0, 48_000);
        synth.next_sample(48_000);
        synth.note_on(2, 100.0, 0.2, 1.0, 48_000);
        for _ in 0..expected_fade_frames(48_000) / 2 {
            synth.next_sample(48_000);
        }
        let before = synth.next_sample(48_000);
        synth.note_on(3, 100.0, 0.4, 1.0, 48_000);
        assert_eq!(synth.next_sample(48_000), before);
    }

    #[test]
    fn mono_and_legato_return_to_the_previous_held_note() {
        let notes = demo_1();
        for mode in [VoiceMode::Monophonic, VoiceMode::Legato] {
            let mut synth = Synth::new(2, Waveform::Sine, mode);
            let mut expected = Voice::new(Waveform::Sine);
            synth.note_on(1, notes[0].frequency, notes[0].amplitude, 0.25, 1_000);
            expected.start_held(&notes[0], 0.25);
            for _ in 0..37 {
                assert_eq!(synth.next_sample(1_000), expected.next_sample(1_000));
            }
            synth.note_on(2, notes[1].frequency, notes[1].amplitude, 0.25, 1_000);
            check_handoff(&mut synth, &mut expected, &notes[1], 53);
            synth.note_off(2, 0.25, 1_000);
            check_handoff(&mut synth, &mut expected, &notes[0], 100);
            assert_eq!(synth.live_notes.len(), 1);
            assert_eq!(synth.live_notes[0].id, 1);
        }
    }

    #[test]
    fn all_notes_off_clears_held_keys_and_finishes_release_tails() {
        let notes = demo_1();
        for mode in [
            VoiceMode::Polyphonic,
            VoiceMode::Monophonic,
            VoiceMode::Legato,
        ] {
            let mut synth = Synth::new(2, Waveform::Sine, mode);
            synth.note_on(1, notes[0].frequency, notes[0].amplitude, 0.25, 1_000);
            synth.note_on(2, notes[1].frequency, notes[1].amplitude, 0.25, 1_000);
            for _ in 0..100 {
                synth.next_sample(1_000);
            }
            synth.all_notes_off(1_000);
            assert!(synth.live_notes.is_empty());
            for _ in 0..210 {
                synth.next_sample(1_000);
            }
            assert!(synth.voices.iter().all(|voice| !voice.active));
        }
    }

    #[test]
    fn scope_trigger_follows_the_lowest_sounding_voice_and_its_release_tail() {
        let mut synth = Synth::new(2, Waveform::Sine, VoiceMode::Polyphonic);
        let mut note = demo_1().remove(0);
        note.frequency = 125.0;
        assert!(!synth.scope_trigger(1_000));
        synth.note_on(1, note.frequency, note.amplitude, 0.25, 1_000);
        note.frequency = 250.0;
        synth.note_on(2, note.frequency, note.amplitude, 0.25, 1_000);
        assert!(synth.scope_trigger(1_000));
        for _ in 0..4 {
            synth.next_sample(1_000);
        }
        // The higher voice has wrapped, but the lower one is only half-way.
        assert!(!synth.scope_trigger(1_000));
        synth.note_off(1, 0.25, 1_000);
        assert!(!synth.scope_trigger(1_000));
        for _ in 0..4 {
            synth.next_sample(1_000);
        }
        assert!(synth.scope_trigger(1_000));
        for _ in 0..201 {
            synth.next_sample(1_000);
        }
        assert!(!synth.voices[0].active);
        assert!(synth.voices[1].active);
        // Read-only display queries do not affect synthesis.
        let before = synth.voices[1].oscillator_position();
        synth.scope_trigger(1_000);
        assert_eq!(before, synth.voices[1].oscillator_position());
    }

    #[test]
    fn live_envelope_changes_affect_new_notes_without_changing_release_tails() {
        let mut synth = Synth::new(2, Waveform::Sine, VoiceMode::Polyphonic);
        let mut first = demo_1().remove(0);
        first.env = synth.envelope();
        let mut old_voice = Voice::new(Waveform::Sine);
        old_voice.start_held(&first, 0.25);
        synth.note_on(1, first.frequency, first.amplitude, 0.25, 1_000);
        for _ in 0..100 {
            assert_eq!(synth.next_sample(1_000), old_voice.next_sample(1_000));
        }
        synth.note_off(1, 0.25, 1_000);
        old_voice.release(1_000);
        let mut second = first.clone();
        second.frequency = 330.0;
        second.env = Adsr::new(0.3, 0.2, 0.25, 0.8);
        synth.set_envelope(second.env);
        let mut new_voice = Voice::new(Waveform::Sine);
        new_voice.start_held(&second, 0.25);
        synth.note_on(2, second.frequency, second.amplitude, 0.25, 1_000);
        for _ in 0..500 {
            let expected = old_voice.next_sample(1_000) + new_voice.next_sample(1_000);
            assert_eq!(synth.next_sample(1_000), expected);
        }
    }

    #[test]
    fn returning_mono_notes_and_connected_legato_keep_their_envelopes() {
        for mode in [VoiceMode::Monophonic, VoiceMode::Legato] {
            let mut synth = Synth::new(1, Waveform::Sine, mode);
            let mut first = demo_1().remove(0);
            first.env = synth.envelope();
            let mut expected = Voice::new(Waveform::Sine);
            expected.start_held(&first, 0.25);
            synth.note_on(1, first.frequency, first.amplitude, 0.25, 1_000);
            for _ in 0..37 {
                assert_eq!(synth.next_sample(1_000), expected.next_sample(1_000));
            }
            let mut second = first.clone();
            second.frequency = 330.0;
            second.env = Adsr::new(0.4, 0.2, 0.1, 0.5);
            synth.set_envelope(second.env);
            synth.note_on(2, second.frequency, second.amplitude, 0.25, 1_000);
            check_handoff(&mut synth, &mut expected, &second, 53);
            synth.note_off(2, 0.25, 1_000);
            check_handoff(&mut synth, &mut expected, &first, 100);
        }
    }

    #[test]
    fn scheduled_notes_use_their_own_envelopes() {
        let mut synth = Synth::new(1, Waveform::Sine, VoiceMode::Polyphonic);
        synth.set_envelope(Adsr::new(1.0, 1.0, 0.0, 2.0));
        let note = demo_1().remove(0);
        let mut expected = Voice::new(Waveform::Sine);
        expected.start(&note, 0.25);
        synth.play_note(&note, 0.25, 1_000);
        for _ in 0..4_000 {
            assert_eq!(synth.next_sample(1_000), expected.next_sample(1_000));
        }
    }

    #[test]
    fn changing_voice_mode_releases_old_notes_and_uses_the_new_allocation() {
        let modes = [
            VoiceMode::Polyphonic,
            VoiceMode::Monophonic,
            VoiceMode::Legato,
        ];
        for from in modes {
            for to in modes {
                if from == to {
                    continue;
                }
                let mut synth = Synth::new(3, Waveform::Sine, from);
                synth.note_on(1, 220.0, 0.5, 0.25, 1_000);
                synth.note_on(2, 330.0, 0.5, 0.25, 1_000);
                for _ in 0..100 {
                    synth.next_sample(1_000);
                }
                synth.set_voice_mode(to, 1_000);
                assert_eq!(synth.mode, to);
                assert!(synth.live_notes.is_empty());
                assert!(synth.voices.iter().any(|voice| voice.active));
                for _ in 0..210 {
                    synth.next_sample(1_000);
                }
                assert!(synth.voices.iter().all(|voice| !voice.active));
                // IDs from the old mode can be pressed again, with fresh tracking.
                synth.note_on(1, 220.0, 0.5, 0.25, 1_000);
                synth.note_on(2, 330.0, 0.5, 0.25, 1_000);
                let active = synth.voices.iter().filter(|voice| voice.active).count();
                assert_eq!(active, if to == VoiceMode::Polyphonic { 2 } else { 1 });
                synth.note_off(2, 0.25, 1_000);
                synth.note_off(1, 0.25, 1_000);
                for _ in 0..210 {
                    synth.next_sample(1_000);
                }
                assert!(synth.voices.iter().all(|voice| !voice.active));
            }
        }
    }

    #[test]
    fn selecting_the_current_mode_does_not_release_held_notes() {
        let mut synth = Synth::new(2, Waveform::Sine, VoiceMode::Polyphonic);
        synth.note_on(1, 220.0, 0.5, 0.25, 1_000);
        synth.set_voice_mode(VoiceMode::Polyphonic, 1_000);
        assert_eq!(synth.live_notes.len(), 1);
        for _ in 0..1_000 {
            synth.next_sample(1_000);
        }
        assert!(synth.voices[0].active);
    }
}
