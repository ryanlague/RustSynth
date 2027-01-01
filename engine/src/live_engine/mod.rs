mod instruments;
use crate::{config, constants};
use crate::{
    instrument::DrumRange,
    instrument_set::{InstrumentSet, KitFile},
    instrument_type::TrackRole,
    oscillator::OscillatorBank,
    presets::InstrumentKind,
    song::{Song, SongTrack},
};
use instruments::Instruments;
use std::sync::{Arc, Mutex};

use crate::{
    envelope::Adsr,
    input::{DEFAULT_INPUT_ID, InputConfig, InputId, InputKind, NoteRoute, RoutingError},
    looper::{LoopNoteEvent, LoopSettings, LoopState, Looper, Velocity},
    metronome::Metronome,
    mixer::{Mixer, MixerConfig, Source},
    oscilloscope::{Oscilloscope, ScopeWriter},
    phrase::Phrase,
    synth::{Formants, LiveKey, Synth, VoiceMode, VoiceSettings},
    synth_event::SynthEvent,
    transport::Transport,
    waveform::Waveform,
};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SynthSettings {
    #[serde(default = "default_amplitude")]
    pub amplitude: f64,
    #[serde(default)]
    pub filter: crate::synth::ToneFilter,
    /// Parallel body resonance in percent, shared by all voices.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub body_resonance: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formants: Option<crate::synth::Formants>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phrase: Option<Phrase>,
    #[serde(flatten)]
    pub oscillators: OscillatorBank,
    pub mode: VoiceMode,
    pub env: Adsr,
    pub octave_shift: i8,
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

impl SynthSettings {
    fn for_role(kind: InstrumentKind, role: TrackRole, sounds: Option<&InstrumentSet>) -> Self {
        sounds.map_or_else(|| kind.preset().settings, |set| set.sound(kind, role))
    }

    pub fn step(&self, index: usize) -> Option<Formants> {
        let base = self.formants?;
        Some(
            self.phrase
                .as_ref()
                .and_then(|p| p.steps().get(index))
                .map_or(base, |s| s.apply(base)),
        )
    }

    fn configure_tone(&self, synth: &mut Synth) {
        synth.set_envelope(self.env);
        if self.phrase.is_some() {
            synth.set_phrase_tone(self.filter, self.body_resonance);
        } else {
            synth.set_tone(self.filter, self.body_resonance, self.formants);
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(0.0..=config::MAX_SYNTH_AMPLITUDE).contains(&self.amplitude) {
            return Err(format!(
                "amplitude must be 0–{}",
                config::MAX_SYNTH_AMPLITUDE
            ));
        }
        if !(config::MIN_OCTAVE_SHIFT..=config::MAX_OCTAVE_SHIFT).contains(&self.octave_shift) {
            return Err(format!(
                "octave shift must be {}–{}",
                config::MIN_OCTAVE_SHIFT,
                config::MAX_OCTAVE_SHIFT
            ));
        }
        self.oscillators.validate()?;
        if self.body_resonance > 100 {
            return Err("Body resonance must be 0–100%".into());
        }
        if let Some(formants) = self.formants {
            formants.validate()?;
        }
        if let Some(phrase) = &self.phrase {
            if self.formants.is_none() {
                return Err("A vocal phrase needs formants".into());
            }
            phrase.validate()?;
        }
        self.filter.validate()?;
        self.env.validate()
    }
}

fn default_amplitude() -> f64 {
    config::LIVE_NOTE_AMPLITUDE
}

#[derive(Clone, Copy)]
struct NoteSound {
    pitch: u8,
    octave_shift: i8,
    component: Option<VoiceSettings>,
    gain: f64,
}

/// Keep the oscillator bank once per drum component, even for wide key ranges.
struct DrumMap {
    keys: [Option<DrumKey>; constants::MIDI_PITCH_COUNT],
    components: Vec<VoiceSettings>,
}

#[derive(Clone, Copy)]
struct DrumKey {
    component: usize,
    pitch: u8,
    octave_shift: i8,
    gain: f32,
}

impl DrumMap {
    fn new(ranges: &[DrumRange], kit: &KitFile) -> Box<Self> {
        let mut map = Box::new(Self {
            keys: [None; constants::MIDI_PITCH_COUNT],
            components: Vec::with_capacity(kit.sounds.len()),
        });
        for (kind, settings) in &kit.sounds {
            let component = map.components.len();
            map.components.push(VoiceSettings {
                oscillators: settings.oscillators,
                env: settings.env,
            });
            for range in ranges.iter().filter(|r| r.kind == *kind) {
                let fixed_pitch = range.play_pitch.or_else(|| kit.pitches.get(kind).copied());
                for pitch in range.first..=range.last {
                    map.keys[usize::from(pitch)] = Some(DrumKey {
                        component,
                        pitch: fixed_pitch.unwrap_or(pitch),
                        octave_shift: settings.octave_shift,
                        gain: range.gain,
                    });
                }
            }
        }
        map
    }

    fn note_sound(&self, pitch: u8) -> Option<NoteSound> {
        let key = self.keys.get(usize::from(pitch))?.as_ref()?;
        Some(NoteSound {
            pitch: key.pitch,
            octave_shift: key.octave_shift,
            component: Some(self.components[key.component]),
            gain: f64::from(key.gain),
        })
    }
}

/// An instrument definition and its live keyboard voice pool.
pub struct Instrument {
    id: u8,
    drum_map: Option<Box<DrumMap>>,
    settings: SynthSettings,
    keyboard: Option<Box<Synth>>,
    key_group: usize,
    key_pressed: bool,
    scope: Option<Box<ScopeWriter>>,
    level: f32,
}

impl Instrument {
    pub fn new(id: u8, settings: SynthSettings) -> Box<Self> {
        let mut instrument = Self::playback(id, settings);
        let mut keyboard = Synth::new(config::LIVE_VOICES, settings.oscillators, settings.mode);
        settings.configure_tone(&mut keyboard);
        instrument.keyboard = Some(Box::new(keyboard));
        instrument
    }

    /// Trigger a live keyboard without recording a sequencer event.
    pub fn press(&mut self, id: u16, pitch: u8, rate: u32) {
        let sound = self.note_sound(pitch);
        let syllable = self.settings.phrase.as_ref().and_then(|phrase| {
            self.key_pressed = true;
            self.settings.step(phrase.index(self.id, self.key_group))
        });
        if let (Some(sound), Some(synth)) = (sound, self.keyboard.as_deref_mut()) {
            LiveEngine::note_on(synth, id, sound, Velocity::default(), rate, syllable);
        }
    }

    pub fn release(&mut self, id: u16, rate: u32) {
        if let Some(synth) = &mut self.keyboard {
            synth.note_off(id, config::LIVE_GLOBAL_AMPLITUDE, rate);
        }
    }

    fn advance_key_group(&mut self) {
        if self.key_pressed {
            self.key_pressed = false;
            self.key_group = self.key_group.wrapping_add(1);
        }
    }

    /// Render a standalone keyboard to the Studio monitor.
    pub fn keyboard_sample(&mut self, rate: u32) -> f32 {
        self.advance_key_group();
        self.keyboard.as_mut().map_or(0., |s| {
            (s.next_sample(rate) * self.settings.amplitude) as f32
        })
    }

    fn playback(id: u8, settings: SynthSettings) -> Box<Self> {
        Box::new(Self {
            id,
            drum_map: None,
            settings,
            keyboard: None,
            key_group: 0,
            key_pressed: false,
            scope: None,
            level: 0.0,
        })
    }
    fn from_slot(
        slot: &crate::instrument::Instrument,
        sounds: Option<&InstrumentSet>,
        kit: &mut Option<KitFile>,
        live: bool,
    ) -> Box<Self> {
        let settings =
            SynthSettings::for_role(slot.kind, TrackRole::for_instrument(slot.kind), sounds);
        let mut instrument = if live {
            Self::new(slot.id, settings)
        } else {
            Self::playback(slot.id, settings)
        };
        if !slot.drum_map.is_empty() {
            let kit = kit.get_or_insert_with(|| {
                sounds.map(|set| set.drums).unwrap_or_default().definition()
            });
            instrument.set_drum_map(&slot.drum_map, kit);
        }
        instrument
    }

    fn set_drum_map(&mut self, ranges: &[DrumRange], kit: &KitFile) {
        self.drum_map = (!ranges.is_empty()).then(|| DrumMap::new(ranges, kit));
    }

    fn note_sound(&self, pitch: u8) -> Option<NoteSound> {
        match &self.drum_map {
            Some(map) => map.note_sound(pitch),
            None => Some(NoteSound {
                pitch,
                octave_shift: self.settings.octave_shift,
                component: None,
                gain: 1.0,
            }),
        }
    }

    fn attach_scope(&mut self, scope: Oscilloscope) {
        self.scope = Some(Box::new(ScopeWriter::new(scope)));
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LoopStatus {
    pub state: LoopState,
    pub settings: LoopSettings,
    pub position: usize,
    pub length: usize,
    pub armed: bool,
    pub click_enabled: bool,
    pub click_solo: bool,
    pub sample_rate: u32,
    pub voice_limit_reached: bool,
    pub input_note_limit_reached: bool,
    pub recording_limit_reached: bool,
    pub routing_error: Option<RoutingError>,
    pub audio_error: Option<crate::audio_error::AudioError>,
    pub output_channels: usize,
    pub bus_peaks: [f32; config::MAX_MIXER_BUSES],
    pub bus_levels: [f32; config::MAX_MIXER_BUSES],
    pub track_levels: [f32; config::NOTE_ID_COUNT],
    pub synth_levels: [f32; config::NOTE_ID_COUNT],
    pub output_clipped: bool,
}

impl Default for LoopStatus {
    fn default() -> Self {
        Self {
            state: LoopState::Stopped,
            settings: LoopSettings::default(),
            position: 0,
            length: 1,
            armed: false,
            click_enabled: true,
            click_solo: false,
            sample_rate: config::STATUS_FALLBACK_SAMPLE_RATE,
            voice_limit_reached: false,
            input_note_limit_reached: false,
            recording_limit_reached: false,
            routing_error: None,
            audio_error: None,
            output_channels: 2,
            bus_peaks: [0.0; config::MAX_MIXER_BUSES],
            bus_levels: [0.0; config::MAX_MIXER_BUSES],
            track_levels: [0.0; config::NOTE_ID_COUNT],
            synth_levels: [0.0; config::NOTE_ID_COUNT],
            output_clipped: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TrackStatus {
    pub is_audio: bool,
    pub id: u8,
    pub synth_id: u8,
    pub input: Option<InputId>,
    pub state: LoopState,
    pub armed: bool,
    pub muted: bool,
    pub solo: bool,
    pub volume: f32,
    pub recording_full: bool,
    pub level: f32,
}

impl TrackStatus {
    fn new(id: u8) -> Self {
        Self {
            id,
            is_audio: false,
            synth_id: 1,
            input: Some(DEFAULT_INPUT_ID),
            state: LoopState::Stopped,
            armed: false,
            muted: false,
            solo: false,
            volume: 1.0,
            recording_full: false,
            level: 0.0,
        }
    }
}

type ScopeRegistry = Arc<Mutex<Vec<(u8, Oscilloscope)>>>;

#[derive(Clone)]
pub struct LoopMonitor {
    status: Arc<Mutex<LoopStatus>>,
    tracks: Arc<Mutex<Vec<TrackStatus>>>,
    retired: Arc<Mutex<Option<Box<LoopTrack>>>>,
    scopes: Option<ScopeRegistry>,
}

impl Default for LoopMonitor {
    fn default() -> Self {
        Self {
            scopes: Some(ScopeRegistry::default()),
            ..Self::headless()
        }
    }
}

impl LoopMonitor {
    /// Track playback status without allocating or recording waveforms.
    pub fn headless() -> Self {
        Self {
            status: Arc::new(Mutex::new(LoopStatus::default())),
            tracks: Arc::new(Mutex::new(vec![TrackStatus::new(1)])),
            retired: Arc::new(Mutex::new(None)),
            scopes: None,
        }
    }

    pub fn attach_scope(&self, instrument: &mut Instrument, rate: u32) {
        let Some(registry) = &self.scopes else { return };
        let scope = Oscilloscope::new(rate);
        let mut scopes = registry.lock().unwrap();
        scopes.retain(|(id, _)| *id != instrument.id);
        scopes.push((instrument.id, scope.clone()));
        instrument.attach_scope(scope);
    }

    pub fn read_scopes(&self) -> Vec<(u8, Oscilloscope)> {
        self.scopes
            .as_ref()
            .map(|registry| registry.lock().unwrap().clone())
            .unwrap_or_default()
    }

    pub fn read(&self) -> LoopStatus {
        // Destruction of deleted tracks happens on the UI thread, never in audio.
        let mut retired = self.retired.lock().unwrap().take();
        while let Some(mut node) = retired {
            retired = node.next.take();
        }
        *self.status.lock().unwrap()
    }
    pub fn replace_tracks(&self, project: &crate::song::Song) {
        *self.tracks.lock().unwrap() = project
            .tracks
            .iter()
            .map(|t| TrackStatus {
                is_audio: t.audio.is_some(),
                id: t.id,
                synth_id: t.instrument_id,
                input: t.input,
                state: LoopState::Stopped,
                armed: false,
                muted: t.muted,
                solo: t.solo,
                volume: t.volume,
                recording_full: false,
                level: 0.0,
            })
            .collect();
    }
    pub fn read_tracks(&self) -> Vec<TrackStatus> {
        self.tracks.lock().unwrap().clone()
    }
    pub fn register_track(&self, id: u8) {
        self.tracks.lock().unwrap().push(TrackStatus::new(id));
    }
    pub fn assign_synth(&self, id: u8, synth_id: u8) {
        if let Some(track) = self
            .tracks
            .lock()
            .unwrap()
            .iter_mut()
            .find(|track| track.id == id)
        {
            track.synth_id = synth_id;
        }
    }

    pub fn remove_track(&self, id: u8) {
        self.tracks.lock().unwrap().retain(|track| track.id != id);
    }
}

/// Prepared on the UI thread, then transferred into an intrusive list without
/// allocating or resizing a collection in the audio callback.
pub struct LoopTrack {
    id: u8,
    role: Option<TrackRole>,
    // The track may use a different role from its mixer instrument.
    role_mode: VoiceMode,
    requires_polyphony: bool,
    assignment_priority: u8,
    pub synth_id: u8,
    pub input: Option<InputId>,
    recording: Option<crate::storage::audio::Recording>,
    playback: Synth,
    phrase: Option<(Phrase, Formants)>,
    looper: Looper,
    muted: bool,
    solo: bool,
    volume: f32,
    level: f32,
    synth_amplitude: f64,
    octave_shift: i8,
    next: Option<Box<LoopTrack>>,
}

impl LoopTrack {
    fn from_song_track(
        saved: &SongTrack,
        kind: InstrumentKind,
        sounds: Option<&InstrumentSet>,
        transport: &Transport,
        rate: u32,
    ) -> Box<Self> {
        let settings = SynthSettings::for_role(kind, saved.resolved_role(kind), sounds);
        let mut track = Self::new(
            saved.id,
            settings.oscillators,
            settings.mode,
            settings.env,
            rate,
        );
        track.role = saved.role;
        track.requires_polyphony = saved.requires_polyphony;
        track.set_voice_mode(settings.mode, rate);
        track.assignment_priority = saved.assignment_priority;
        track.synth_id = saved.instrument_id;
        track.set_tone(settings);
        track.input = saved.input;
        track.muted = saved.muted;
        track.solo = saved.solo;
        track.volume = saved.volume;
        track.looper.tempo = transport.tempo.clone();
        track.looper.configure(transport.settings, rate);
        track.looper.restore(&saved.events);
        track
    }

    fn set_tone(&mut self, settings: SynthSettings) {
        self.synth_amplitude = settings.amplitude;
        self.octave_shift = settings.octave_shift;
        self.playback.set_oscillators(settings.oscillators);
        settings.configure_tone(&mut self.playback);
        self.phrase = settings.phrase.zip(settings.formants);
    }

    fn play(&mut self, id: u8, mut sound: NoteSound, velocity: Velocity, rate: u32, group: usize) {
        if sound.component.is_none() {
            sound.octave_shift = self.octave_shift;
        }
        let syllable = self
            .phrase
            .as_ref()
            .filter(|_| sound.component.is_none())
            .map(|(phrase, base)| phrase.steps()[phrase.index(self.id, group)].apply(*base));
        LiveEngine::note_on(
            &mut self.playback,
            u16::from(id),
            sound,
            velocity,
            rate,
            syllable,
        );
    }

    fn sync_voices(
        &mut self,
        instrument: &Instrument,
        previous: &[(u8, u8, Velocity, usize)],
        rate: u32,
    ) {
        let mut current = [(0, 0, Velocity::default(), 0); config::NOTE_ID_COUNT];
        let count = self.looper.playing_notes(&mut current);
        let current = &current[..count];
        // Single-voice instruments must replay the suffix after a change in key order.
        let polyphonic = self.playback.voice_mode() == VoiceMode::Polyphonic;
        let mut keep = [None; config::NOTE_ID_COUNT];
        let mut next = 0;
        for &(id, pitch, velocity, group) in previous {
            let matches = |n: &(u8, u8, Velocity, usize)| {
                (n.0, n.1) == (id, pitch) && (self.phrase.is_none() || n.3 == group)
            };
            let unchanged = if polyphonic {
                current.iter().any(matches)
            } else {
                current.get(next).is_some_and(matches)
            };
            if unchanged {
                keep[id as usize] = Some(velocity);
                next += 1;
            } else {
                self.playback
                    .note_off(u16::from(id), config::LIVE_GLOBAL_AMPLITUDE, rate);
            }
        }
        for &(id, pitch, velocity, group) in current {
            let Some(sound) = instrument.note_sound(pitch) else {
                continue;
            };
            if let Some(old) = keep[id as usize] {
                if old != velocity {
                    self.playback.set_held_velocity(
                        u16::from(id),
                        velocity,
                        config::LIVE_GLOBAL_AMPLITUDE,
                    );
                }
            } else {
                self.play(id, sound, velocity, rate, group);
            }
        }
    }

    fn set_voice_mode(&mut self, mode: VoiceMode, rate: u32) {
        self.role_mode = mode;
        self.apply_voice_mode(rate);
    }

    fn apply_voice_mode(&mut self, rate: u32) {
        self.playback.set_voice_mode(
            if self.requires_polyphony {
                VoiceMode::Polyphonic
            } else {
                self.role_mode
            },
            rate,
        );
    }

    fn record_press(&mut self, instruments: &Instruments, id: u8, pitch: u8) {
        if self.looper.state() != LoopState::Recording {
            return;
        }
        if instruments
            .get(self.synth_id)
            .and_then(|node| node.note_sound(pitch))
            .is_some()
        {
            self.looper.record_event(LoopNoteEvent::On {
                id,
                pitch,
                velocity: Default::default(),
            });
        }
    }

    pub fn new(
        id: u8,
        bank: impl Into<OscillatorBank>,
        mode: VoiceMode,
        env: Adsr,
        sample_rate: u32,
    ) -> Box<Self> {
        let mut playback = Synth::new(config::LIVE_VOICES, bank, mode);
        playback.set_envelope(env);
        Box::new(Self {
            id,
            role: None,
            role_mode: mode,
            requires_polyphony: false,
            assignment_priority: 0,
            recording: None,
            synth_id: 1,
            input: Some(DEFAULT_INPUT_ID),
            playback,
            phrase: None,
            looper: Looper::new(LoopSettings::default(), sample_rate),
            muted: false,
            solo: false,
            volume: 1.0,
            level: 0.0,
            synth_amplitude: config::LIVE_NOTE_AMPLITUDE,
            octave_shift: 0,
            next: None,
        })
    }
}

fn detach(list: &mut Option<Box<LoopTrack>>, id: u8) -> Option<Box<LoopTrack>> {
    let mut link = list;
    while link.as_ref().is_some_and(|track| track.id != id) {
        link = &mut link.as_mut().unwrap().next;
    }
    let mut track = link.take()?;
    *link = track.next.take();
    Some(track)
}

type ScopeSignals = [SynthSignal; config::NOTE_ID_COUNT];

#[derive(Clone, Copy, Default)]
struct SynthSignal {
    sample: f64,
    reference: Option<(f64, f64)>,
}
impl SynthSignal {
    fn add(&mut self, sample: f64, reference: Option<(f64, f64)>) {
        self.sample += sample;
        if let Some(candidate) = reference
            && self.reference.is_none_or(|current| candidate.0 < current.0)
        {
            self.reference = Some(candidate);
        }
    }
}

fn render_keyboard(
    keyboard: &mut Synth,
    amplitude: f64,
    id: u8,
    rate: u32,
    mixer: &mut Mixer,
    signals: Option<&mut ScopeSignals>,
    tap: &mut impl crate::oscillator::LayerTap,
) -> f64 {
    let reference = if signals.is_some() && amplitude > 0.0 {
        keyboard.lowest_oscillator()
    } else {
        None
    };
    tap.source(id, amplitude);
    let sample = keyboard.next_sample_with_layers(rate, tap) * amplitude;
    mixer.add(Source::Synth(id), sample);
    if let Some(signals) = signals {
        signals[usize::from(id)] = SynthSignal { sample, reference };
    }
    sample
}

impl LoopTrack {
    fn render(
        &mut self,
        rate: u32,
        has_solo: bool,
        position: Option<usize>,
        mixer: &mut Mixer,
        signals: Option<&mut ScopeSignals>,
        tap: &mut impl crate::oscillator::LayerTap,
    ) {
        let audible = !self.muted && (!has_solo || self.solo);
        let reference =
            if signals.is_some() && audible && self.volume > 0.0 && self.synth_amplitude > 0.0 {
                self.playback.lowest_oscillator()
            } else {
                None
            };
        tap.source(
            self.synth_id,
            if audible {
                self.synth_amplitude * f64::from(self.volume)
            } else {
                0.
            },
        );
        let sample = match &self.recording {
            Some(stem) => position.map_or(0., |frame| stem.sample(frame)),
            None => self.playback.next_sample_with_layers(rate, tap) * self.synth_amplitude,
        };
        let output = if audible {
            sample * f64::from(self.volume)
        } else {
            0.0
        };
        self.level = mixer.follow_level(self.level, output);
        mixer.add(Source::Track(self.id), output);
        if let Some(signals) = signals {
            signals[usize::from(self.synth_id)].add(output, reference);
        }
    }
}

/// Validated snapshot that can cross from Studio to the audio callback.
pub struct SequenceEdit {
    song: crate::song::Song,
    tempo: crate::tempo::TempoMap,
}

impl SequenceEdit {
    pub fn new(song: &crate::song::Song) -> Result<Self, String> {
        song.validate()?;
        Ok(Self {
            song: song.clone(),
            tempo: crate::tempo::TempoMap::new(&song.tempo_changes),
        })
    }
}

pub struct LiveEngine {
    external_solo: bool,
    scope_signals: Option<Box<ScopeSignals>>,
    instruments: Instruments,
    selected_synth: u8,
    tracks: Option<Box<LoopTrack>>,
    retiring: Option<Box<LoopTrack>>,
    garbage: Option<Box<LoopTrack>>,
    transport: Transport,
    metronome: Metronome,
    click_solo: bool,
    mixer: Box<Mixer>,
    output_channels: usize,
    keys_held: [[Option<u8>; config::NOTE_ID_COUNT]; config::MAX_INPUTS],
    input_note_limit_reached: bool,
    inputs: [Option<InputKind>; config::MAX_INPUTS],
    routing_error: Option<RoutingError>,
    note_routes: [[bool; config::NOTE_ID_COUNT]; config::MAX_INPUTS],
    sample_rate: u32,
    monitor: LoopMonitor,
}

impl LiveEngine {
    pub fn new(
        waveform: Waveform,
        mode: VoiceMode,
        sample_rate: u32,
        monitor: LoopMonitor,
    ) -> Self {
        let bank = waveform.into();
        let mut first = Instrument::new(
            1,
            SynthSettings {
                amplitude: crate::config::LIVE_NOTE_AMPLITUDE,
                filter: Default::default(),
                body_resonance: 0,
                formants: None,
                phrase: None,
                oscillators: bank,
                octave_shift: 0,
                mode,
                env: Adsr::default(),
            },
        );
        monitor.attach_scope(&mut first, sample_rate);
        let mut instruments = Instruments::new(true, 1);
        instruments.insert(first);
        let mut engine = Self::base(
            instruments,
            1,
            sample_rate,
            monitor,
            Transport::new(sample_rate),
        );
        let input = DEFAULT_INPUT_ID.index().expect("valid default input");
        engine.inputs[input] = Some(InputKind::UpperKeys);
        engine.note_routes[input][usize::from(engine.selected_synth)] = true;
        engine.tracks = Some(LoopTrack::new(1, bank, mode, Adsr::default(), sample_rate));
        engine.publish_status();
        engine
    }

    fn base(
        instruments: Instruments,
        selected_synth: u8,
        sample_rate: u32,
        monitor: LoopMonitor,
        transport: Transport,
    ) -> Self {
        Self {
            external_solo: false,
            scope_signals: monitor
                .scopes
                .as_ref()
                .map(|_| Box::new([SynthSignal::default(); config::NOTE_ID_COUNT])),
            instruments,
            selected_synth,
            tracks: None,
            retiring: None,
            garbage: None,
            transport,
            metronome: Metronome::new(sample_rate),
            click_solo: false,
            mixer: Mixer::prepare_at_rate(MixerConfig::default(), 2, sample_rate).unwrap(),
            output_channels: 2,
            keys_held: [[None; config::NOTE_ID_COUNT]; config::MAX_INPUTS],
            input_note_limit_reached: false,
            inputs: [None; config::MAX_INPUTS],
            routing_error: None,
            note_routes: [[false; config::NOTE_ID_COUNT]; config::MAX_INPUTS],
            sample_rate,
            monitor,
        }
    }

    pub(crate) fn from_project_tracks(
        project: &Song,
        rate: u32,
        monitor: Option<LoopMonitor>,
        ids: Option<&[u8]>,
        instruments: Option<InstrumentSet>,
    ) -> Result<Box<Self>, String> {
        let live = monitor.is_some();
        let monitor = monitor.unwrap_or_else(LoopMonitor::headless);
        let sounds = instruments.as_ref();
        let bank = if live {
            Instruments::studio(project, sounds, &monitor, rate)
        } else {
            Instruments::new(false, ids.map_or(0, <[u8]>::len))
        };
        let transport = Transport::from_song(project, rate);
        let mut engine = Box::new(Self::base(
            bank,
            project.selected_instrument,
            rate,
            monitor,
            transport,
        ));
        engine.metronome.set_enabled(project.click_enabled);
        engine.click_solo = project.click_solo;
        // A solo on another player must silence this subset too, including its click.
        engine.external_solo = ids.is_some_and(|ids| {
            project
                .tracks
                .iter()
                .any(|t| t.solo && !ids.contains(&t.id))
        });
        let mut kit = None;
        let mut budget = config::MAX_STEM_FRAMES;
        for saved in project.tracks.iter().rev() {
            if ids.is_some_and(|ids| !ids.contains(&saved.id)) {
                continue;
            }
            let slot = project
                .instrument(saved.instrument_id)
                .expect("validated instrument");
            if !live && engine.instrument(slot.id).is_none() {
                engine
                    .instruments
                    .insert(Instrument::from_slot(slot, sounds, &mut kit, false));
            }
            let mut track =
                LoopTrack::from_song_track(saved, slot.kind, sounds, &engine.transport, rate);
            track.recording = saved
                .audio
                .as_ref()
                .map(|stem| stem.prepare(rate, &mut budget))
                .transpose()?;
            track.next = engine.tracks.take();
            engine.tracks = Some(track);
        }
        if live {
            engine
                .configure_inputs(&project.resolved_inputs())
                .expect("validated inputs");
            engine
                .configure_note_routes(&project.resolved_note_routes())
                .expect("validated note routes");
        } else if engine.instrument(engine.selected_synth).is_none() {
            engine.selected_synth = engine
                .tracks
                .as_ref()
                .expect("nonempty assignment")
                .synth_id;
        }
        Ok(engine)
    }

    pub fn configure_outputs(
        &mut self,
        channels: usize,
        config: MixerConfig,
    ) -> Result<(), String> {
        self.mixer = Mixer::prepare_at_rate(config, channels, self.sample_rate)?;
        self.output_channels = channels;
        Ok(())
    }

    /// Keep queued delay audio only when the physical output layout is unchanged.
    pub fn update_output_mixer(&mut self, channels: usize, mut mixer: Box<Mixer>) {
        mixer.inherit_delay_history(&mut self.mixer);
        self.set_output_mixer(channels, mixer);
    }

    pub fn set_output_mixer(&mut self, channels: usize, mut mixer: Box<Mixer>) {
        mixer.set_meter_sample_rate(self.sample_rate);
        self.mixer = mixer;
        self.output_channels = channels;
    }

    pub fn configure_inputs(&mut self, inputs: &[InputConfig]) -> Result<(), String> {
        let mut table = [None; config::MAX_INPUTS];
        for input in inputs {
            let index = input
                .id
                .index()
                .ok_or_else(|| RoutingError::InputLimit.message())?;
            if table[index].is_some() {
                return Err("Duplicate input ID".into());
            }
            table[index] = Some(input.kind);
        }
        self.inputs = table;
        Ok(())
    }
    pub fn configure_note_routes(&mut self, routes: &[NoteRoute]) -> Result<(), String> {
        let mut table = [[false; config::NOTE_ID_COUNT]; config::MAX_INPUTS];
        for route in routes {
            let index = route.input.index().ok_or("Unknown note input")?;
            if self.inputs[index].is_none() {
                return Err(RoutingError::UnknownInput.message());
            }
            if table[index].iter().filter(|active| **active).count() >= config::MAX_SYNTHS_PER_INPUT
            {
                return Err(RoutingError::ConnectionLimit.message());
            }
            if self.instrument(route.synth_id).is_none() {
                return Err(format!(
                    "Note route refers to missing synth {}",
                    route.synth_id
                ));
            }
            if std::mem::replace(&mut table[index][usize::from(route.synth_id)], true) {
                return Err("Duplicate note route".into());
            }
        }
        self.note_routes = table;
        Ok(())
    }
    fn live_synth_mut(&mut self, id: u8) -> Option<&mut Synth> {
        self.instrument_mut(id)?.keyboard.as_deref_mut()
    }
    fn release_input(&mut self, input: InputId) {
        let Some(index) = input.index() else {
            return;
        };
        for id in 0..=u8::MAX {
            if self.keys_held[index][usize::from(id)].is_some() {
                self.handle(SynthEvent::Off { input, id });
            }
        }
    }
    pub fn envelope(&self) -> Adsr {
        self.instrument(self.selected_synth)
            .expect("selected instrument")
            .settings
            .env
    }
    fn instrument(&self, id: u8) -> Option<&Instrument> {
        self.instruments.get(id)
    }
    fn instrument_mut(&mut self, id: u8) -> Option<&mut Instrument> {
        self.instruments.get_mut(id)
    }
    fn select_synth(&mut self, id: u8) {
        if self.instrument(id).is_some() {
            self.selected_synth = id;
        }
    }

    fn each_track(&mut self, mut operation: impl FnMut(&mut LoopTrack)) {
        let mut cursor = self.tracks.as_deref_mut();
        while let Some(track) = cursor {
            operation(track);
            cursor = track.next.as_deref_mut();
        }
    }
    /// Last syllable reached on this track, including after a seek.
    pub fn phrase_step(&self, id: u8) -> Option<usize> {
        let track = self.track(id)?;
        let (phrase, _) = track.phrase.as_ref()?;
        if !track.playback.is_active() {
            return None;
        }
        Some(phrase.index(id, track.looper.group()?))
    }

    fn track(&self, id: u8) -> Option<&LoopTrack> {
        std::iter::successors(self.tracks.as_deref(), |track| track.next.as_deref())
            .find(|track| track.id == id)
    }
    fn track_mut(&mut self, id: u8) -> Option<&mut LoopTrack> {
        let mut cursor = self.tracks.as_deref_mut();
        while let Some(track) = cursor {
            if track.id == id {
                return Some(track);
            }
            cursor = track.next.as_deref_mut();
        }
        None
    }
    // Sound a held input on a destination without recording another note event.
    fn play_key(&mut self, synth_id: u8, input: InputId, id: u8, pitch: u8) {
        let rate = self.sample_rate;
        if let Some(node) = self.instrument_mut(synth_id) {
            node.press(input.note_id(id), pitch, rate);
        }
    }

    fn resume_input(&mut self, index: usize, synth_id: u8) {
        let input = InputId((index + 1) as u8);
        for id in 0..=u8::MAX {
            if let Some(pitch) = self.keys_held[index][usize::from(id)] {
                self.play_key(synth_id, input, id, pitch);
            }
        }
    }

    fn resume_keyboard(&mut self, previous: &Self) {
        for (index, kind) in self.inputs.into_iter().enumerate() {
            let Some(kind) = kind else { continue };
            let Some(source) = previous.inputs.iter().position(|k| *k == Some(kind)) else {
                continue;
            };
            if previous.keys_held[source].iter().all(Option::is_none) {
                continue;
            }
            for id in 0..=u8::MAX {
                if let Some(pitch) = previous.keys_held[source][usize::from(id)] {
                    self.handle(SynthEvent::On {
                        input: InputId((index + 1) as u8),
                        id,
                        pitch,
                    });
                }
            }
        }
    }

    fn release_keyboard(&mut self) {
        self.input_note_limit_reached = false;
        for index in 0..config::MAX_INPUTS {
            self.release_input(InputId((index + 1) as u8));
        }
        for synth in self.instruments.synths() {
            synth.all_notes_off(self.sample_rate);
        }
    }
    fn stop_loop(&mut self) {
        self.transport.stop();
        let rate = self.sample_rate;
        self.each_track(|track| {
            track.looper.stop();
            track.playback.all_notes_off(rate);
        });
    }
    pub fn handle(&mut self, event: SynthEvent) {
        match event {
            SynthEvent::ConfigureInput { id, kind } => {
                if let Some(index) = id.index() {
                    if self.inputs[index] != Some(kind) {
                        self.release_input(id);
                    }
                    self.inputs[index] = Some(kind);
                    self.routing_error = None;
                } else {
                    self.routing_error = Some(RoutingError::InputLimit);
                }
            }
            SynthEvent::RemoveInput(id) => {
                if let Some(index) = id.index() {
                    self.release_input(id);
                    self.inputs[index] = None;
                    self.note_routes[index].fill(false);
                    self.each_track(|track| {
                        if track.input == Some(id) {
                            track.input = None;
                        }
                    });
                    self.routing_error = None;
                }
            }
            SynthEvent::EditSynth { id, settings } => self.edit_synth(id, *settings),
            SynthEvent::NoteRoute {
                input,
                synth_id,
                enabled,
            } => {
                let Some(index) = input.index() else {
                    self.routing_error = Some(RoutingError::UnknownInput);
                    return;
                };
                if self.inputs[index].is_none() {
                    self.routing_error = Some(RoutingError::UnknownInput);
                    return;
                }
                if self.instrument(synth_id).is_none() {
                    self.routing_error = Some(RoutingError::UnknownSynth);
                    return;
                }
                if enabled
                    && !self.note_routes[index][usize::from(synth_id)]
                    && self.note_routes[index]
                        .iter()
                        .filter(|active| **active)
                        .count()
                        >= config::MAX_SYNTHS_PER_INPUT
                {
                    self.routing_error = Some(RoutingError::ConnectionLimit);
                    return;
                }
                {
                    self.routing_error = None;
                    if enabled && !self.note_routes[index][usize::from(synth_id)] {
                        self.resume_input(index, synth_id);
                    } else if !enabled {
                        let held = self.keys_held[index];
                        let rate = self.sample_rate;
                        if let Some(synth) = self.live_synth_mut(synth_id) {
                            for id in 0..=u8::MAX {
                                if held[usize::from(id)].is_some() {
                                    synth.note_off(
                                        input.note_id(id),
                                        config::LIVE_GLOBAL_AMPLITUDE,
                                        rate,
                                    );
                                }
                            }
                        }
                    }
                    self.note_routes[index][usize::from(synth_id)] = enabled;
                }
            }
            SynthEvent::TrackInput { id, input } => {
                if input
                    .is_none_or(|id| id.index().is_some_and(|index| self.inputs[index].is_some()))
                    && let Some(track) = self.track_mut(id)
                {
                    if track.looper.state() == LoopState::Recording {
                        return;
                    }
                    track.input = input;
                }
            }
            SynthEvent::SetMixer(mut mixer, reply) => {
                mixer.inherit_delay_history(&mut self.mixer);
                std::mem::swap(&mut self.mixer, &mut mixer);
                self.mixer.set_meter_sample_rate(self.sample_rate);
                // The UI may close its acknowledgement channel while shutting down.
                drop(reply.try_send(mixer));
            }
            SynthEvent::ResetMixerMeters => self.mixer.reset_meters(),
            SynthEvent::ClearAudioError => {
                for synth in self.instruments.synths() {
                    synth.clear_audio_error();
                }
                self.each_track(|track| track.playback.clear_audio_error());
            }
            SynthEvent::ClearVoiceWarning => {
                for synth in self.instruments.synths() {
                    synth.clear_voice_limit_warning();
                }
                self.each_track(|track| track.playback.clear_voice_limit_warning());
                let mut cursor = self.retiring.as_deref_mut();
                while let Some(track) = cursor {
                    track.playback.clear_voice_limit_warning();
                    cursor = track.next.as_deref_mut();
                }
            }
            SynthEvent::Snapshot(mut project, reply) => {
                // Buffers were reserved by the UI; copying events never allocates here.
                let mut recording = false;
                self.each_track(|track| {
                    recording |=
                        track.looper.armed() || track.looper.state() == LoopState::Recording;
                });
                let result = if recording {
                    Err("Finish recording or disarm all tracks before taking a snapshot".into())
                } else {
                    project.click_enabled = self.metronome.enabled();
                    project.click_solo = self.click_solo;
                    for saved in &mut project.tracks {
                        if let Some(track) = self.track(saved.id) {
                            saved.instrument_id = track.synth_id;
                            saved.audio = track.recording.as_ref().map(|r| r.stem.clone());
                            saved.role = track.role;
                            saved.requires_polyphony = track.requires_polyphony;
                            saved.assignment_priority = track.assignment_priority;
                            saved.input = track.input;
                            saved.muted = track.muted;
                            saved.solo = track.solo;
                            saved.volume = track.volume;
                            saved.events.extend_from_slice(track.looper.events());
                        }
                    }
                    Ok(project)
                };
                // The UI may close its acknowledgement channel while shutting down.
                drop(reply.try_send(result));
            }
            SynthEvent::ReplaceEngine(mut replacement, reply) => {
                // Both engines are owned by boxes. The old engine is destroyed by UI.
                replacement.resume_keyboard(self);
                std::mem::swap(self, &mut replacement);
                // The UI may close its acknowledgement channel while shutting down.
                drop(reply.try_send(replacement));
            }
            SynthEvent::AddSynth(instrument) => {
                if self.instrument(instrument.id).is_some() {
                    return;
                }
                self.mixer.reset_source(Source::Synth(instrument.id));
                self.instruments.insert(instrument);
            }
            SynthEvent::SelectSynth(id) => self.select_synth(id),

            SynthEvent::TrackSynth { id, synth_id } => {
                let Some(settings) = self.instrument(synth_id).map(|node| node.settings) else {
                    return;
                };
                let rate = self.sample_rate;
                if let Some(track) = self.track_mut(id)
                    && track.synth_id != synth_id
                {
                    track.playback.all_notes_off(rate);
                    track.synth_id = synth_id;
                    track.role = None;
                    track.set_tone(settings);
                    track.set_voice_mode(settings.mode, rate);
                }
            }
            SynthEvent::On { input, id, pitch } => {
                let Some(index) = input.index() else {
                    return;
                };
                if self.inputs[index].is_none() {
                    return;
                }
                if pitch > constants::MIDI_MAX_PITCH
                    || self.keys_held[index][usize::from(id)].is_some()
                {
                    return;
                }
                if self
                    .keys_held
                    .iter()
                    .flatten()
                    .filter(|pitch| pitch.is_some())
                    .count()
                    >= config::MAX_HELD_INPUT_NOTES
                {
                    self.input_note_limit_reached = true;
                    return;
                }
                self.keys_held[index][usize::from(id)] = Some(pitch);
                let mut cursor = self.tracks.as_deref_mut();
                while let Some(track) = cursor {
                    if track.input == Some(input) {
                        track.record_press(&self.instruments, id, pitch);
                    }
                    cursor = track.next.as_deref_mut();
                }
                for synth_id in 1..=u8::MAX {
                    if self.note_routes[index][usize::from(synth_id)] {
                        self.play_key(synth_id, input, id, pitch);
                    }
                }
            }
            SynthEvent::Off { input, id } => {
                let Some(index) = input.index() else {
                    return;
                };
                self.keys_held[index][usize::from(id)] = None;
                if self.keys_held.iter().flatten().all(Option::is_none) {
                    self.input_note_limit_reached = false;
                }
                self.each_track(|track| {
                    if track.input == Some(input) {
                        track.looper.record_event(LoopNoteEvent::Off { id });
                    }
                });
                let rate = self.sample_rate;
                for synth_id in 1..=u8::MAX {
                    if self.note_routes[index][usize::from(synth_id)]
                        && let Some(synth) = self.live_synth_mut(synth_id)
                    {
                        synth.note_off(input.note_id(id), config::LIVE_GLOBAL_AMPLITUDE, rate);
                    }
                }
            }
            SynthEvent::AllOff => self.release_keyboard(),
            SynthEvent::PlayLoop(settings) => {
                if !self.transport.running && settings.is_valid() {
                    self.transport.play(settings, self.sample_rate);
                    let rate = self.sample_rate;
                    self.each_track(|track| {
                        track.playback.all_notes_off(rate);
                        track.looper.configure(settings, rate);
                        track.looper.play();
                    });
                }
            }
            SynthEvent::ArmTrack(id) => {
                if self.transport.running
                    && let Some(synth_id) = self
                        .track(id)
                        .filter(|t| t.recording.is_none())
                        .map(|track| track.synth_id)
                {
                    self.select_synth(synth_id);
                    self.track_mut(id).unwrap().looper.arm_recording();
                }
            }
            SynthEvent::AddTrack(mut track) => {
                track.input = track.input.filter(|input| {
                    input
                        .index()
                        .is_some_and(|index| self.inputs[index].is_some())
                });
                // IDs are stable, even when another track has been deleted.
                if self.track(track.id).is_some() {
                    track.next = self.garbage.take();
                    self.garbage = Some(track);
                    return;
                }
                let Some(instrument) = self.instrument(track.synth_id) else {
                    self.routing_error = Some(RoutingError::UnknownSynth);
                    track.next = self.garbage.take();
                    self.garbage = Some(track);
                    return;
                };
                let settings = instrument.settings;
                track.set_voice_mode(settings.mode, self.sample_rate);
                track.set_tone(settings);
                track.looper.tempo = self.transport.tempo.clone();
                track
                    .looper
                    .configure(self.transport.settings, self.sample_rate);
                if self.transport.running {
                    track.looper.play();
                    track
                        .looper
                        .follow_transport(self.transport.position, false);
                }
                self.mixer.reset_source(Source::Track(track.id));
                track.next = self.tracks.take();
                self.tracks = Some(track);
            }
            SynthEvent::DeleteTrack(id) => {
                if let Some(mut track) = detach(&mut self.tracks, id) {
                    track.looper.stop();
                    track.playback.all_notes_off(self.sample_rate);
                    track.next = self.retiring.take();
                    self.retiring = Some(track);
                }
            }
            SynthEvent::SoloTrack { id, solo } => {
                if let Some(track) = self.track_mut(id) {
                    track.solo = solo;
                }
            }
            SynthEvent::MuteTrack { id, muted } => {
                if let Some(track) = self.track_mut(id) {
                    track.muted = muted;
                }
            }
            SynthEvent::TrackVolume { id, volume } => {
                if volume.is_finite()
                    && let Some(track) = self.track_mut(id)
                {
                    track.volume = volume.clamp(0.0, 1.0);
                }
            }
            SynthEvent::SetBpm(bpm) => {
                if bpm.is_finite() && (config::MIN_BPM..=config::MAX_BPM).contains(&bpm) {
                    self.transport.set_bpm(bpm, self.sample_rate);
                    let position = self.transport.position;
                    let rate = self.sample_rate;
                    self.each_track(|track| track.looper.set_bpm(bpm, position, rate));
                }
            }
            SynthEvent::StopLoop => self.stop_loop(),
            SynthEvent::SetClick(enabled) => self.metronome.set_enabled(enabled),
            SynthEvent::SoloClick(solo) => self.click_solo = solo,
            SynthEvent::SetWaveform(waveform) => {
                let id = self.selected_synth;
                let Some(instrument) = self.instrument_mut(id) else {
                    return;
                };
                if instrument.drum_map.is_some() {
                    return;
                }
                instrument.settings.oscillators.set_first_waveform(waveform);
                if let Some(keyboard) = &mut instrument.keyboard {
                    keyboard.set_waveform(waveform);
                }
                self.each_track(|track| {
                    if track.synth_id == id {
                        track.playback.set_waveform(waveform);
                    }
                });
            }

            SynthEvent::Shutdown => {
                self.release_keyboard();
                self.stop_loop();
                self.metronome.set_enabled(false);
            }
        }
    }
    fn note_on(
        synth: &mut Synth,
        id: u16,
        sound: NoteSound,
        velocity: Velocity,
        sample_rate: u32,
        syllable: Option<Formants>,
    ) {
        let frequency = crate::note::Note::frequency_for_pitch(sound.pitch, sound.octave_shift);
        synth.start_live_note(
            LiveKey {
                syllable,
                id,
                frequency,
                amplitude: sound.gain,
                velocity,
            },
            config::LIVE_GLOBAL_AMPLITUDE,
            sample_rate,
            sound.component,
        );
    }
    fn has_solo(&self) -> bool {
        self.external_solo
            || self.click_solo
            || std::iter::successors(self.tracks.as_deref(), |t| t.next.as_deref()).any(|t| t.solo)
    }
    #[cfg(test)]
    pub fn next_sample(&mut self) -> f32 {
        let mut frame = [0.0; 2];
        self.next_frame(&mut frame)
    }
    /// Set the session speed on a prepared engine before scheduling playback.
    pub fn set_tempo_percent(&mut self, percent: u8) {
        assert!(!self.transport.running);
        self.transport.tempo.set_percent(percent);
        self.each_track(|track| track.looper.tempo.set_percent(percent));
    }

    /// Prepare a fresh assignment at a musical position before handing it to audio.
    pub fn start_at_beat(&mut self, beat: f64) {
        let settings = self.transport.settings;
        self.handle(SynthEvent::PlayLoop(settings));
        let rate = self.sample_rate;
        let position = self.sample_at_beat(beat).min(self.transport.length - 1);
        self.transport.position = position;
        self.metronome.seek(&self.transport);
        if position > 0 {
            let mut cursor = self.tracks.as_deref_mut();
            while let Some(track) = cursor {
                track.looper.seek_playback(&self.transport);
                if let Some(instrument) = self.instruments.get(track.synth_id) {
                    track.sync_voices(instrument, &[], rate);
                }
                cursor = track.next.as_deref_mut();
            }
        }
    }

    /// Resolve a preview region once per edit, including written tempo changes.
    pub fn preview_samples(&self, start: f64, end: f64) -> std::ops::Range<usize> {
        let start = self.sample_at_beat(start).min(self.transport.length - 1);
        start
            ..self
                .sample_at_beat(end)
                .clamp(start + 1, self.transport.length)
    }

    fn sample_at_beat(&self, beat: f64) -> usize {
        let clock = &self.transport;
        clock
            .tempo
            .sample_at(beat, clock.settings.bpm, self.sample_rate)
    }

    pub fn seek_preview_beat(&mut self, beat: f64) {
        self.seek_preview(self.sample_at_beat(beat));
    }

    pub fn preview_position(&self) -> usize {
        self.transport.position
    }

    pub fn seek_preview(&mut self, position: usize) {
        self.transport.position = position.min(self.transport.length - 1);
        self.metronome.seek(&self.transport);
        let mut cursor = self.tracks.as_deref_mut();
        while let Some(track) = cursor {
            track.playback.all_notes_off(self.sample_rate);
            track.looper.seek_playback(&self.transport);
            if let Some(instrument) = self.instruments.get(track.synth_id) {
                track.sync_voices(instrument, &[], self.sample_rate);
            }
            cursor = track.next.as_deref_mut();
        }
    }

    /// Audition unsaved components without changing the shared kit library.
    pub fn apply_preview_kit(
        &mut self,
        song: &crate::song::Song,
        kit: &KitFile,
    ) -> Result<(), String> {
        kit.validate()?;
        for slot in &song.instruments {
            if !slot.drum_map.is_empty()
                && let Some(instrument) = self.instrument_mut(slot.id)
            {
                slot.validate_drum_map()?;
                instrument.set_drum_map(&slot.drum_map, kit);
            }
        }
        Ok(())
    }

    fn edit_keyboard(&mut self, id: u8, settings: SynthSettings) {
        let rate = self.sample_rate;
        if let Some(node) = self.instrument_mut(id) {
            if node.settings.phrase != settings.phrase {
                node.key_group = 0;
                node.key_pressed = false;
            }
            node.settings = settings;
        } else {
            return;
        }
        if let Some(synth) = self.live_synth_mut(id) {
            let mode_changed = synth.voice_mode() != settings.mode;
            synth.set_oscillators(settings.oscillators);
            settings.configure_tone(synth);
            synth.set_voice_mode(settings.mode, rate);
            if mode_changed {
                for index in 0..config::MAX_INPUTS {
                    if self.note_routes[index][usize::from(id)] {
                        self.resume_input(index, id);
                    }
                }
            }
        }
    }

    pub fn edit_synth(&mut self, id: u8, settings: SynthSettings) {
        self.edit_keyboard(id, settings);
        let rate = self.sample_rate;
        self.each_track(|track| {
            if track.synth_id == id {
                track.set_tone(settings);
                track.set_voice_mode(settings.mode, rate);
            }
        });
    }

    /// Change a Studio patch in place, retaining the running transport.
    pub fn update_preview_sound(&mut self, id: u8, settings: SynthSettings) {
        if self
            .instrument(id)
            .is_none_or(|node| node.drum_map.is_some())
        {
            return;
        }
        self.edit_keyboard(id, settings);
        let Some(instrument) = self.instruments.get(id) else {
            return;
        };
        let mut cursor = self.tracks.as_deref_mut();
        while let Some(track) = cursor {
            if track.synth_id == id {
                // A role override can give the track a different sound from its keyboard.
                let old_mode = track.playback.voice_mode();
                let old_octave = track.octave_shift;
                track.set_tone(settings);
                track.set_voice_mode(settings.mode, self.sample_rate);
                track.playback.set_preview_envelope(settings.env);
                if old_octave != track.octave_shift || old_mode != track.playback.voice_mode() {
                    track.playback.all_notes_off(self.sample_rate);
                    track.sync_voices(instrument, &[], self.sample_rate);
                }
            }
            cursor = track.next.as_deref_mut();
        }
    }

    pub fn is_playing(&self) -> bool {
        self.transport.running
    }

    pub fn playback_beat(&self) -> f64 {
        self.transport.tempo.beat_at(
            self.transport.position as f64 / f64::from(self.sample_rate),
            self.transport.settings.bpm,
        )
    }

    /// Apply a validated editor sequence to an already playing preview, keeping its track selection.
    pub fn update_sequence(&mut self, edit: &SequenceEdit) {
        let song = &edit.song;
        let tempo = &edit.tempo;
        let rate = self.sample_rate;
        let timing_changed = self.transport.settings != song.settings
            || self.transport.tempo.changes() != tempo.changes();
        if self.transport.time_signature != song.time_signature {
            self.transport.time_signature = song.time_signature;
            self.metronome.seek(&self.transport);
        }
        if timing_changed {
            let beat = self.playback_beat() % f64::from(song.settings.beats);
            self.transport.tempo = tempo.clone();
            self.transport.play(song.settings, rate);
            self.transport.position = tempo
                .sample_at(beat, song.settings.bpm, rate)
                .min(self.transport.length - 1);
            self.metronome.seek(&self.transport);
        }
        let mut cursor = self.tracks.as_deref_mut();
        while let Some(track) = cursor {
            if let Some(saved) = song.tracks.iter().find(|t| t.id == track.id)
                && let Some(instrument) = self.instruments.get(track.synth_id)
            {
                track.volume = saved.volume;
                let mode_changed = track.requires_polyphony != saved.requires_polyphony;
                if timing_changed || mode_changed || track.looper.events() != saved.events {
                    let mut old = [(0, 0, Velocity::default(), 0); config::NOTE_ID_COUNT];
                    let count = track.looper.playing_notes(&mut old);
                    track.looper.restore(&saved.events);
                    track.looper.seek_playback(&self.transport);
                    let previous_mode = track.playback.voice_mode();
                    if mode_changed {
                        track.requires_polyphony = saved.requires_polyphony;
                        track.apply_voice_mode(rate);
                    }
                    let reset = previous_mode != track.playback.voice_mode();
                    track.sync_voices(instrument, if reset { &[] } else { &old[..count] }, rate);
                }
            }
            cursor = track.next.as_deref_mut();
        }
    }

    /// Preserve oscillator and envelope state for tracks that stay on this player.
    pub fn inherit_playing_voices(&mut self, previous: &mut Self) {
        self.each_track(|track| {
            if let Some(old) = previous.track_mut(track.id) {
                std::mem::swap(&mut track.playback, &mut old.playback);
            }
        });
    }

    pub fn next_frame(&mut self, frame: &mut [f32]) -> f32 {
        self.next_frame_with_layers(frame, &mut ())
    }

    pub fn next_frame_with_layers(
        &mut self,
        frame: &mut [f32],
        tap: &mut impl crate::oscillator::LayerTap,
    ) -> f32 {
        self.mixer.begin_frame();
        let has_solo = self.has_solo();
        let rate = self.sample_rate;
        for instrument in self.instruments.keyboards() {
            instrument.advance_key_group();
            if let Some(keyboard) = &mut instrument.keyboard {
                let sample = render_keyboard(
                    keyboard,
                    instrument.settings.amplitude,
                    instrument.id,
                    rate,
                    &mut self.mixer,
                    self.scope_signals.as_deref_mut(),
                    tap,
                );
                instrument.level = self.mixer.follow_level(instrument.level, sample);
            }
        }
        let instruments = &self.instruments;
        let mut cursor = self.tracks.as_deref_mut();
        while let Some(track) = cursor {
            while let Some(event) = track.looper.next_event() {
                match event {
                    LoopNoteEvent::On {
                        id,
                        pitch,
                        velocity,
                    } => {
                        if let Some(instrument) = instruments.get(track.synth_id) {
                            if let Some(sound) = instrument.note_sound(pitch) {
                                track.play(
                                    id,
                                    sound,
                                    velocity,
                                    rate,
                                    track.looper.group().unwrap_or_default(),
                                );
                            }
                        } else {
                            self.routing_error = Some(RoutingError::UnknownSynth);
                        }
                    }
                    LoopNoteEvent::Off { id } => {
                        track
                            .playback
                            .note_off(u16::from(id), config::LIVE_GLOBAL_AMPLITUDE, rate)
                    }
                }
            }
            track.render(
                rate,
                has_solo,
                self.transport.running.then_some(self.transport.position),
                &mut self.mixer,
                self.scope_signals.as_deref_mut(),
                tap,
            );
            cursor = track.next.as_deref_mut();
        }
        let mut link = &mut self.retiring;
        while link.is_some() {
            let track = link.as_mut().unwrap();
            track.render(
                rate,
                has_solo,
                None,
                &mut self.mixer,
                self.scope_signals.as_deref_mut(),
                tap,
            );
            if track.playback.is_active() {
                link = &mut link.as_mut().unwrap().next;
            } else {
                let mut done = link.take().unwrap();
                *link = done.next.take();
                done.next = self.garbage.take();
                self.garbage = Some(done);
            }
        }
        let click = self.metronome.next_sample(&self.transport);
        self.mixer.add(
            Source::Click,
            if !has_solo || self.click_solo {
                click
            } else {
                0.0
            },
        );
        let wrapped = self.transport.advance();
        let mut finished = [false; config::MAX_INPUTS];
        let mut recording = [false; config::MAX_INPUTS];
        let held = &self.keys_held;
        let position = self.transport.position;
        let mut cursor = self.tracks.as_deref_mut();
        while let Some(track) = cursor {
            let before = track.looper.state();
            track.looper.follow_transport(position, wrapped);
            let after = track.looper.state();
            if before == LoopState::Playing && after == LoopState::Recording {
                track.playback.all_notes_off(rate);
                let row = track
                    .input
                    .and_then(InputId::index)
                    .map(|index| &held[index]);
                for (id, pitch) in row.into_iter().flatten().enumerate() {
                    if let Some(pitch) = pitch {
                        track.record_press(&self.instruments, id as u8, *pitch);
                    }
                }
            }
            if let Some(index) = track.input.and_then(InputId::index) {
                finished[index] |= before == LoopState::Recording && after == LoopState::Playing;
                recording[index] |= after == LoopState::Recording;
            }
            cursor = track.next.as_deref_mut();
        }
        for index in 0..config::MAX_INPUTS {
            if finished[index] && !recording[index] {
                self.release_input(InputId((index + 1) as u8));
            }
        }
        if let Some(signals) = &self.scope_signals {
            for instrument in self.instruments.keyboards() {
                if let Some(scope) = &mut instrument.scope {
                    let signal = signals[usize::from(instrument.id)];
                    let trigger = signal.reference.is_some_and(|(frequency, phase)| {
                        phase < std::f64::consts::TAU * frequency / f64::from(rate)
                    });
                    scope.push(signal.sample as f32, trigger);
                }
            }
        }
        self.mixer.finish_frame(frame)
    }
    pub fn flush_scopes(&mut self) {
        for instrument in self.instruments.keyboards() {
            if let Some(scope) = &mut instrument.scope {
                scope.flush();
            }
        }
    }
    pub fn scope_trigger(&self) -> bool {
        let has_solo = self.has_solo();
        let tracks = std::iter::successors(self.tracks.as_deref(), |track| track.next.as_deref())
            .filter(|track| {
                !track.muted
                    && (!has_solo || track.solo)
                    && track.volume > 0.0
                    && track.synth_amplitude > 0.0
                    && self.mixer.audible(Source::Track(track.id))
            })
            .filter_map(|track| track.playback.lowest_oscillator());
        let retiring =
            std::iter::successors(self.retiring.as_deref(), |track| track.next.as_deref())
                .filter(|track| {
                    !track.muted
                        && (!has_solo || track.solo)
                        && track.volume > 0.0
                        && track.synth_amplitude > 0.0
                        && self.mixer.audible(Source::Track(track.id))
                })
                .filter_map(|track| track.playback.lowest_oscillator());
        let keyboards = self
            .instruments
            .iter()
            .filter(|node| {
                node.settings.amplitude > 0.0 && self.mixer.audible(Source::Synth(node.id))
            })
            .filter_map(|node| node.keyboard.as_deref().and_then(Synth::lowest_oscillator));
        keyboards
            .chain(tracks)
            .chain(retiring)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .is_some_and(|(frequency, phase)| {
                phase < std::f64::consts::TAU * frequency / f64::from(self.sample_rate)
            })
    }
    pub fn publish_status(&mut self) {
        let mut state = if self.transport.running {
            LoopState::Playing
        } else {
            LoopState::Stopped
        };
        let mut armed = false;
        let mut recording_limit_reached = false;
        let mut track_levels = [0.0; config::NOTE_ID_COUNT];
        let mut cursor = self.tracks.as_deref();
        if let Ok(mut statuses) = self.monitor.tracks.try_lock() {
            while let Some(track) = cursor {
                track_levels[usize::from(track.id)] = track.level;
                recording_limit_reached |= track.looper.recording_full();
                if track.looper.state() == LoopState::Recording {
                    state = LoopState::Recording;
                }
                armed |= track.looper.armed();
                if let Some(status) = statuses.iter_mut().find(|status| status.id == track.id) {
                    *status = TrackStatus {
                        is_audio: track.recording.is_some(),
                        id: track.id,
                        synth_id: track.synth_id,
                        input: track.input,
                        state: track.looper.state(),
                        armed: track.looper.armed(),
                        muted: track.muted,
                        solo: track.solo,
                        volume: track.volume,
                        recording_full: track.looper.recording_full(),
                        level: track.level,
                    };
                }
                cursor = track.next.as_deref();
            }
        } else {
            while let Some(track) = cursor {
                track_levels[usize::from(track.id)] = track.level;
                recording_limit_reached |= track.looper.recording_full();
                if track.looper.state() == LoopState::Recording {
                    state = LoopState::Recording;
                }
                armed |= track.looper.armed();
                cursor = track.next.as_deref();
            }
        }
        if let Ok(mut status) = self.monitor.status.try_lock() {
            let mut synth_levels = [0.0; config::NOTE_ID_COUNT];
            for instrument in self.instruments.iter() {
                synth_levels[usize::from(instrument.id)] = instrument.level;
            }
            *status = LoopStatus {
                state,
                settings: self.transport.settings,
                position: self.transport.position,
                length: self.transport.length,
                armed,
                click_enabled: self.metronome.enabled(),
                click_solo: self.click_solo,
                sample_rate: self.sample_rate,
                input_note_limit_reached: self.input_note_limit_reached,
                recording_limit_reached,
                routing_error: self.routing_error,
                audio_error: self
                    .instruments
                    .iter()
                    .find_map(|n| n.keyboard.as_deref().and_then(Synth::audio_error))
                    .or_else(|| {
                        std::iter::successors(self.tracks.as_deref(), |t| t.next.as_deref())
                            .find_map(|t| t.playback.audio_error())
                    }),
                output_channels: self.output_channels,
                bus_peaks: self.mixer.meters().0,
                bus_levels: self.mixer.levels(),
                track_levels,
                synth_levels,
                output_clipped: self.mixer.meters().1,
                voice_limit_reached: self.instruments.iter().any(|n| {
                    n.keyboard
                        .as_deref()
                        .is_some_and(Synth::voice_limit_reached)
                }) || std::iter::successors(self.tracks.as_deref(), |t| {
                    t.next.as_deref()
                })
                .any(|t| t.playback.voice_limit_reached()),
            };
        }
        if let Ok(mut retired) = self.monitor.retired.try_lock()
            && retired.is_none()
        {
            *retired = self.garbage.take();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selected_keyboard(engine: &LiveEngine) -> &Synth {
        engine
            .instrument(engine.selected_synth)
            .unwrap()
            .keyboard
            .as_deref()
            .unwrap()
    }

    #[test]
    fn phrase_chords_seek_tempo_handoff_and_wrap_agree() {
        use crate::{
            looper::RecordedEvent,
            storage::{characters, songs},
        };
        let mut song = songs::get("fur_elise").unwrap();
        let set = characters::get("Nightingale").unwrap().instruments;
        let on = |id| LoopNoteEvent::On {
            id,
            pitch: id,
            velocity: Velocity::default(),
        };
        let off = |id| LoopNoteEvent::Off { id };
        song.tracks[0].events = [
            (0., on(60)),
            (0., on(64)),
            (0.25, off(64)),
            (0.5, on(67)),
            (1., off(60)),
            (1.5, off(67)),
        ]
        .into_iter()
        .map(|(position_beats, event)| RecordedEvent {
            position_beats,
            event,
        })
        .collect();
        let prepare = |rate| song.prepare_playback(&[1], rate, set).unwrap();
        let mut engine = prepare(44100);
        engine.start_at_beat(0.);
        assert_eq!(engine.phrase_step(1), None);
        engine.next_sample();
        assert_eq!(engine.phrase_step(1), Some(0));
        while engine.playback_beat() < 0.75 {
            engine.next_sample();
        }
        assert_eq!(engine.phrase_step(1), Some(1));
        let mut joined = prepare(48000);
        joined.set_tempo_percent(125);
        joined.start_at_beat(0.75);
        assert_eq!(joined.phrase_step(1), engine.phrase_step(1));
        engine.seek_preview(engine.transport.length - 1);
        engine.next_sample();
        engine.next_sample();
        assert_eq!(engine.phrase_step(1), Some(0));
    }

    #[test]
    fn character_layers_reach_the_player_without_changing_the_song() {
        use crate::{
            oscillator::OscillatorSettings,
            storage::{characters, songs},
        };
        let song = songs::get("fur_elise").unwrap();
        let mut profile = characters::catalog()
            .iter()
            .find(|p| p.name == "Linnet")
            .unwrap()
            .clone();
        let bass = song
            .tracks
            .iter()
            .find(|t| {
                t.resolved_role(song.instrument(t.instrument_id).unwrap().kind) == TrackRole::Bass
            })
            .unwrap();
        let mut patch = profile.instruments.sound(
            song.instrument(bass.instrument_id).unwrap().kind,
            TrackRole::Bass,
        );
        let render = |profile: &characters::Profile| {
            let data = serde_json::to_vec(profile).unwrap();
            let restored: characters::Profile = serde_json::from_slice(&data).unwrap();
            restored.validate().unwrap();
            let mut engine = song
                .prepare_playback(&[bass.id], 44100, restored.instruments)
                .unwrap();
            engine.start_at_beat(bass.events[0].position_beats);
            (0..2048).map(|_| engine.next_sample()).collect::<Vec<_>>()
        };
        for layer in patch.oscillators.active_mut() {
            layer.level = 0.;
        }
        profile.instruments.bass.patch = Some(patch);
        assert!(render(&profile).iter().all(|s| *s == 0.));
        patch
            .oscillators
            .add(OscillatorSettings::default())
            .unwrap();
        profile.instruments.bass.patch = Some(patch);
        assert!(render(&profile).iter().any(|s| s.abs() > 0.001));
    }

    #[test]
    fn reordering_overlapping_notes_changes_last_note_priority_during_playback() {
        use crate::looper::RecordedEvent;
        for mode in [VoiceMode::Monophonic, VoiceMode::Legato] {
            let rate = 8000;
            let mut settings = crate::presets::InstrumentKind::Keys.preset().settings;
            settings.mode = mode;
            settings.oscillators = Waveform::Sine.into();
            let instrument = Instrument::new(1, settings);
            let mut track = LoopTrack::new(1, settings.oscillators, mode, settings.env, rate);
            let mut clock = Transport::new(rate);
            clock.play(LoopSettings::default(), rate);
            clock.position = 1000;
            track.looper.play();
            let press = |pitch, beat| RecordedEvent {
                position_beats: beat,
                event: LoopNoteEvent::On {
                    id: pitch,
                    pitch,
                    velocity: Velocity::default(),
                },
            };
            track.looper.restore(&[press(60, 0.), press(69, 0.1)]);
            track.looper.seek_playback(&clock);
            track.sync_voices(&instrument, &[], rate);
            let first = track.playback.lowest_oscillator().unwrap().0;
            let mut old = [(0, 0, Velocity::default(), 0); config::NOTE_ID_COUNT];
            let len = track.looper.playing_notes(&mut old);
            track.looper.restore(&[press(69, 0.), press(60, 0.1)]);
            track.looper.seek_playback(&clock);
            track.sync_voices(&instrument, &old[..len], rate);
            assert!(track.playback.lowest_oscillator().unwrap().0 < first);
        }
    }

    #[test]
    fn live_overlap_toggle_restores_the_selected_roles_mode() {
        let mut song = crate::storage::songs::get("fur_elise").unwrap();
        let set = crate::storage::characters::get("Robin")
            .unwrap()
            .instruments;
        song.tracks[0].role = Some(TrackRole::Lead);
        let id = song.tracks[0].id;
        let mut engine = song
            .prepare_studio(None, 8000, LoopMonitor::default(), Some(set))
            .unwrap();
        for (force, expected) in [(true, VoiceMode::Polyphonic), (false, VoiceMode::Legato)] {
            song.tracks[0].requires_polyphony = force;
            engine.update_sequence(&SequenceEdit::new(&song).unwrap());
            assert_eq!(engine.track(id).unwrap().playback.voice_mode(), expected);
        }
    }

    #[test]
    fn polyphonic_parts_keep_simultaneous_notes_with_single_voice_presets() {
        use crate::instrument_set::{PitchedVoice, SoundId};
        for (name, id, beat) in [
            ("bwv_847", 1, 121.1),
            ("bwv_847", 2, 120.3),
            ("bwv_847", 5, 136.6),
            ("dammit", 7, 7.1),
        ] {
            let path = format!("{}/../data/songs/{name}.json", env!("CARGO_MANIFEST_DIR"));
            let mut song = crate::storage::songs::read(&path).unwrap();
            let set = InstrumentSet {
                lead: PitchedVoice::new(
                    "Strings lead".parse::<SoundId>().unwrap(),
                    VoiceMode::Legato,
                ),
                bass: PitchedVoice::new(
                    "Mellow bass".parse::<SoundId>().unwrap(),
                    VoiceMode::Monophonic,
                ),
                ..Default::default()
            };
            let voice_count = |song: &crate::song::Song| {
                let mut engine = song.prepare_playback(&[id], 8_000, set).unwrap();
                engine.start_at_beat(beat);
                engine.track(id).unwrap().playback.active_voice_count()
            };
            assert_eq!(voice_count(&song), 2, "{name} track {id}");
            song.tracks
                .iter_mut()
                .find(|t| t.id == id)
                .unwrap()
                .requires_polyphony = false;
            assert_eq!(voice_count(&song), 1);
        }
    }

    #[test]
    fn grouped_kit_recording_skips_unmapped_keys_at_the_boundary_and_during_play() {
        let song = crate::storage::songs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../data/songs/clockwork_march.json"
        ))
        .unwrap();
        let mut engine = song
            .prepare_studio(None, 8000, LoopMonitor::default(), None)
            .unwrap();
        engine.handle(SynthEvent::PlayLoop(song.settings));
        engine.handle(SynthEvent::ArmTrack(1));
        engine.transport.position = engine.transport.length - 1;
        let press = |pitch| SynthEvent::On {
            input: DEFAULT_INPUT_ID,
            id: pitch,
            pitch,
        };
        engine.handle(press(63));
        engine.handle(press(36));
        engine.next_sample();
        engine.handle(press(64));
        engine.handle(press(38));
        let events = engine.track(1).unwrap().looper.events();
        assert_eq!(events.len(), 2);
        assert!(matches!(
            events[0].event,
            LoopNoteEvent::On { pitch: 36, .. }
        ));
        assert!(matches!(
            events[1].event,
            LoopNoteEvent::On { pitch: 38, .. }
        ));
    }

    #[test]
    fn grouped_drum_track_and_keyboard_resolve_the_same_component() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../data/songs/clockwork_march.json"
        );
        let song = crate::storage::songs::read(path).unwrap();
        let rate = 8_000;
        let mut engine = song
            .prepare_studio(None, rate, LoopMonitor::default(), None)
            .unwrap();
        let kit = engine.instrument(1).unwrap();
        assert!(kit.note_sound(128).is_none());
        let kick = kit.note_sound(36).unwrap();
        let snare = kit.note_sound(38).unwrap();
        assert_eq!(kick.pitch, 36);
        assert_eq!(kick.octave_shift, 0);
        assert_eq!(
            kick.component.unwrap().oscillators.first_waveform(),
            Waveform::Kick
        );
        assert_eq!(
            snare.component.unwrap().oscillators.first_waveform(),
            Waveform::WhiteNoise
        );
        assert_eq!(kit.note_sound(55).unwrap().pitch, 55);
        assert_eq!(kit.note_sound(62).unwrap().pitch, 62);
        assert!(kit.note_sound(63).is_none());

        engine.handle(SynthEvent::On {
            input: DEFAULT_INPUT_ID,
            id: 1,
            pitch: 63,
        });
        assert!(!selected_keyboard(&engine).is_active());
        engine.handle(SynthEvent::On {
            input: DEFAULT_INPUT_ID,
            id: 2,
            pitch: 36,
        });
        engine.handle(SynthEvent::On {
            input: DEFAULT_INPUT_ID,
            id: 3,
            pitch: 38,
        });
        assert!((0..200).any(|_| engine.next_sample().abs() > 0.001));
        engine.handle(SynthEvent::Off {
            input: DEFAULT_INPUT_ID,
            id: 2,
        });
        engine.handle(SynthEvent::Off {
            input: DEFAULT_INPUT_ID,
            id: 3,
        });
        for _ in 0..rate {
            engine.next_sample();
        }
        assert!(!selected_keyboard(&engine).is_active());

        let mut assigned = song
            .prepare_studio(Some(&[1]), rate, LoopMonitor::default(), None)
            .unwrap();
        assigned.start_at_beat(1.03125);
        assert!((0..200).any(|_| assigned.next_sample().abs() > 0.001));
        assert!(assigned.track(2).is_none());
    }

    #[test]
    fn audio_errors_are_published_and_can_be_dismissed() {
        use crate::audio_error::AudioError;
        let monitor = LoopMonitor::default();
        let mut engine = LiveEngine::new(
            Waveform::FilteredNoise,
            VoiceMode::Polyphonic,
            48_000,
            monitor.clone(),
        );
        engine
            .live_synth_mut(engine.selected_synth)
            .unwrap()
            .note_on(1, f64::NAN, 0.5, 0.25, 48_000);
        engine.publish_status();
        assert_eq!(
            monitor.read().audio_error,
            Some(AudioError::InvalidFrequency)
        );
        engine.handle(SynthEvent::ClearAudioError);
        engine.publish_status();
        assert_eq!(monitor.read().audio_error, None);
    }

    #[test]
    fn replacing_physical_outputs_starts_with_empty_delay_buffers() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            1000,
            LoopMonitor::default(),
        );
        let mut config = MixerConfig::for_device(1);
        config.buses[0].delay_ms = 2.0;
        engine.set_output_mixer(1, Mixer::prepare_at_rate(config.clone(), 1, 1000).unwrap());
        engine.mixer.begin_frame();
        engine.mixer.add(Source::Track(1), 0.5);
        let mut frame = [0.0];
        engine.mixer.finish_frame(&mut frame);
        assert_eq!(frame, [0.0]);
        // A new device can reuse the same virtual channel numbers; its history must still be empty.
        engine.set_output_mixer(1, Mixer::prepare_at_rate(config, 1, 1000).unwrap());
        for _ in 0..4 {
            engine.mixer.begin_frame();
            engine.mixer.finish_frame(&mut frame);
            assert_eq!(frame, [0.0]);
        }
    }

    #[test]
    fn playback_keeps_only_assigned_instruments_even_when_studio_selected_another() {
        let song = crate::storage::songs::get("hey_jude").unwrap();
        let track = song
            .tracks
            .iter()
            .find(|track| track.instrument_id != song.selected_instrument)
            .unwrap();
        let player = song
            .prepare_playback(&[track.id], 8000, InstrumentSet::default())
            .unwrap();
        assert_eq!(player.instruments.iter().count(), 1);
        assert_eq!(player.selected_synth, track.instrument_id);
        assert!(player.instrument(song.selected_instrument).is_none());
        assert!(player.inputs.iter().all(Option::is_none));
        assert!(
            song.prepare_playback(&[], 8000, InstrumentSet::default())
                .is_err()
        );
    }

    #[test]
    fn headless_playback_skips_scopes_without_changing_audio() {
        let song = crate::storage::songs::get("fur_elise").unwrap();
        let visible = LoopMonitor::default();
        let ids: Vec<_> = song.tracks.iter().map(|t| t.id).collect();
        let sounds = InstrumentSet::default();
        let mut studio = song
            .prepare_studio(None, 8000, visible.clone(), Some(sounds))
            .unwrap();
        let mut player = song.prepare_playback(&ids, 8000, sounds).unwrap();
        assert!(player.instruments.iter().all(|i| i.keyboard.is_none()));
        assert!(studio.instruments.iter().all(|i| i.keyboard.is_some()));
        assert_eq!(visible.read_scopes().len(), song.instruments.len());
        assert!(player.scope_signals.is_none());
        assert!(player.monitor.read_scopes().is_empty());
        for instrument in &song.instruments {
            assert!(player.instrument(instrument.id).unwrap().scope.is_none());
            // Independent noise seeds would obscure the bit-for-bit scope comparison.
            let mut patch = studio.instrument(instrument.id).unwrap().settings;
            for layer in patch.oscillators.active_mut() {
                if matches!(
                    layer.waveform,
                    Waveform::FilteredNoise | Waveform::WhiteNoise
                ) {
                    layer.level = 0.;
                }
            }
            studio.edit_synth(instrument.id, patch);
            player.edit_synth(instrument.id, patch);
        }

        studio.start_at_beat(0.0);
        player.start_at_beat(0.0);
        let mut audible = false;
        for _ in 0..16_000 {
            let mut a = [0.0; 2];
            let mut b = [0.0; 2];
            assert_eq!(
                studio.next_frame(&mut a).to_bits(),
                player.next_frame(&mut b).to_bits()
            );
            assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
            audible |= a[0].abs() > 0.001;
        }
        assert!(audible);
    }

    #[test]
    fn synth_scopes_capture_only_their_own_audio_and_return_to_silence() {
        let monitor = LoopMonitor::default();
        let mut engine =
            LiveEngine::new(Waveform::Sine, VoiceMode::Polyphonic, 8000, monitor.clone());
        let silent_scope = Oscilloscope::new(8000);
        let mut second = Instrument::new(2, engine.instrument(1).unwrap().settings);
        second.attach_scope(silent_scope.clone());
        engine.handle(SynthEvent::AddSynth(second));
        engine.handle(SynthEvent::On {
            input: DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        for _ in 0..2000 {
            engine.next_sample();
        }
        engine.flush_scopes();
        let first_scope = monitor.read_scopes()[0].1.clone();
        let mut sounding = vec![0.0; first_scope.sample_count()];
        let mut silent = vec![0.0; silent_scope.sample_count()];
        first_scope.snapshot(&mut sounding);
        silent_scope.snapshot(&mut silent);
        assert!(sounding.iter().any(|s| s.abs() > 0.001));
        assert!(silent.iter().all(|s| *s == 0.0));
        engine.handle(SynthEvent::Off {
            input: DEFAULT_INPUT_ID,
            id: 60,
        });
        for _ in 0..16000 {
            engine.next_sample();
        }
        engine.flush_scopes();
        first_scope.snapshot(&mut sounding);
        assert!(sounding.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn live_synth_meters_are_independent_and_decay_after_release() {
        let monitor = LoopMonitor::default();
        let mut engine =
            LiveEngine::new(Waveform::Sine, VoiceMode::Polyphonic, 8000, monitor.clone());
        engine.handle(SynthEvent::AddSynth(Instrument::new(
            2,
            engine.instrument(1).unwrap().settings,
        )));
        engine.handle(SynthEvent::On {
            input: DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        for _ in 0..2000 {
            engine.next_sample();
        }
        engine.publish_status();
        assert!(monitor.read().synth_levels[1] > 0.01);
        assert_eq!(monitor.read().synth_levels[2], 0.0);
        engine.handle(SynthEvent::SelectSynth(2));
        for _ in 0..100 {
            engine.next_sample();
        }
        engine.publish_status();
        assert!(monitor.read().synth_levels[1] > 0.01);
        assert_eq!(monitor.read().synth_levels[2], 0.0);
        engine.handle(SynthEvent::Off {
            input: DEFAULT_INPUT_ID,
            id: 60,
        });
        for _ in 0..24000 {
            engine.next_sample();
        }
        engine.publish_status();
        assert_eq!(monitor.read().synth_levels[1], 0.0);
    }

    fn edit_selected(engine: &mut LiveEngine, edit: impl FnOnce(&mut SynthSettings)) {
        let id = engine.selected_synth;
        let mut settings = engine.instrument(id).unwrap().settings;
        edit(&mut settings);
        engine.edit_synth(id, settings);
    }

    #[test]
    fn amplitude_changes_held_audio_on_only_its_synth_without_retriggering() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8000,
            LoopMonitor::default(),
        );
        let mut reference = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8000,
            LoopMonitor::default(),
        );
        for target in [&mut engine, &mut reference] {
            target.handle(SynthEvent::AddSynth(Instrument::new(
                2,
                target.instrument(1).unwrap().settings,
            )));
            target.handle(SynthEvent::NoteRoute {
                input: DEFAULT_INPUT_ID,
                synth_id: 2,
                enabled: true,
            });
            let mut config = MixerConfig::default();
            config.add_input(Source::Synth(1));
            config.add_input(Source::Synth(2));
            config.inputs[0].sends[0].pan = -1.0;
            config.inputs[1].sends[0].pan = 1.0;
            target.configure_outputs(2, config).unwrap();
            target.handle(SynthEvent::On {
                input: DEFAULT_INPUT_ID,
                id: 60,
                pitch: 60,
            });
            for _ in 0..100 {
                target.next_sample();
            }
        }
        edit_selected(&mut engine, |settings| settings.amplitude *= 0.5);
        for _ in 0..200 {
            let mut actual = [0.0; 2];
            let mut expected = [0.0; 2];
            engine.next_frame(&mut actual);
            reference.next_frame(&mut expected);
            assert_eq!(actual, [expected[0] * 0.5, expected[1]]);
        }
    }

    #[test]
    fn linked_track_amplitude_changes_are_immediate_and_preserve_note_timing() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        let (mut reference, _) = recorded(VoiceMode::Polyphonic);
        let events = engine.track(1).unwrap().looper.events_for_test();
        for _ in 0..200 {
            engine.next_sample();
            reference.next_sample();
        }
        edit_selected(&mut engine, |settings| settings.amplitude = 0.0);
        for _ in 0..100 {
            assert_eq!(engine.next_sample(), 0.0);
            reference.next_sample();
        }
        edit_selected(&mut engine, |settings| {
            settings.amplitude = config::LIVE_NOTE_AMPLITUDE * 0.5
        });
        for _ in 0..200 {
            assert_eq!(engine.next_sample(), reference.next_sample() * 0.5);
        }
        assert_eq!(engine.track(1).unwrap().looper.events(), events);
        assert_eq!(engine.transport.position, reference.transport.position);
    }

    #[test]
    fn configured_inputs_enforce_limits_and_removal_releases_only_that_input() {
        let monitor = LoopMonitor::default();
        let mut engine =
            LiveEngine::new(Waveform::Sine, VoiceMode::Polyphonic, 8000, monitor.clone());
        assert_eq!(engine.inputs.iter().flatten().count(), 1);
        engine.handle(SynthEvent::ConfigureInput {
            id: InputId(2),
            kind: InputKind::UpperKeys,
        });
        engine.handle(SynthEvent::NoteRoute {
            input: InputId(2),
            synth_id: 1,
            enabled: true,
        });
        engine.handle(SynthEvent::On {
            input: InputId(1),
            id: 60,
            pitch: 60,
        });
        engine.handle(SynthEvent::On {
            input: InputId(2),
            id: 60,
            pitch: 60,
        });
        engine.handle(SynthEvent::TrackInput {
            id: 1,
            input: Some(InputId(2)),
        });
        engine.handle(SynthEvent::RemoveInput(InputId(2)));
        assert_eq!(engine.track(1).unwrap().input, None);
        for _ in 0..2000 {
            engine.next_sample();
        }
        assert!(selected_keyboard(&engine).is_active());
        engine.handle(SynthEvent::Off {
            input: InputId(1),
            id: 60,
        });
        for _ in 0..2000 {
            engine.next_sample();
        }
        assert!(!selected_keyboard(&engine).is_active());
        for id in 2..=config::MAX_SYNTHS_PER_INPUT as u8 + 1 {
            engine.handle(SynthEvent::AddSynth(Instrument::new(
                id,
                engine.instrument(1).unwrap().settings,
            )));
        }
        for id in 2..=config::MAX_SYNTHS_PER_INPUT as u8 {
            engine.handle(SynthEvent::NoteRoute {
                input: InputId(1),
                synth_id: id,
                enabled: true,
            });
        }
        engine.handle(SynthEvent::NoteRoute {
            input: InputId(1),
            synth_id: config::MAX_SYNTHS_PER_INPUT as u8 + 1,
            enabled: true,
        });
        engine.publish_status();
        assert_eq!(
            monitor.read().routing_error,
            Some(RoutingError::ConnectionLimit)
        );
        assert_eq!(
            engine.note_routes[0]
                .iter()
                .filter(|active| **active)
                .count(),
            config::MAX_SYNTHS_PER_INPUT
        );
        engine.handle(SynthEvent::ConfigureInput {
            id: InputId(config::MAX_INPUTS as u8 + 1),
            kind: InputKind::UpperKeys,
        });
        engine.publish_status();
        assert_eq!(monitor.read().routing_error, Some(RoutingError::InputLimit));
    }

    #[test]
    fn track_meters_publish_live_levels_and_decay_after_mute_or_solo() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        add_track(&mut engine, 2);
        for _ in 0..200 {
            engine.next_sample();
        }
        engine.publish_status();
        let level = engine.monitor.read().track_levels[1];
        assert!(level > 0.01);
        assert_eq!(engine.monitor.read_tracks()[0].level, level);
        engine.handle(SynthEvent::MuteTrack { id: 1, muted: true });
        for _ in 0..16000 {
            engine.next_sample();
        }
        engine.publish_status();
        assert_eq!(engine.monitor.read().track_levels[1], 0.0);
        engine.handle(SynthEvent::MuteTrack {
            id: 1,
            muted: false,
        });
        for _ in 0..1600 {
            engine.next_sample();
        }
        assert!(engine.track(1).unwrap().level > 0.0);
        engine.handle(SynthEvent::SoloTrack { id: 2, solo: true });
        for _ in 0..16000 {
            engine.next_sample();
        }
        engine.publish_status();
        assert_eq!(engine.monitor.read().track_levels[1], 0.0);
    }

    #[test]
    fn two_inputs_sharing_a_pitch_keep_separate_ownership_in_every_voice_mode() {
        for mode in [
            VoiceMode::Polyphonic,
            VoiceMode::Monophonic,
            VoiceMode::Legato,
        ] {
            let mut engine = LiveEngine::new(Waveform::Sine, mode, 8000, LoopMonitor::default());
            engine.handle(SynthEvent::ConfigureInput {
                id: crate::input::SECOND_INPUT_ID,
                kind: InputKind::LowerKeys,
            });
            engine.handle(SynthEvent::NoteRoute {
                input: crate::input::SECOND_INPUT_ID,
                synth_id: 1,
                enabled: true,
            });
            engine.handle(SynthEvent::On {
                input: DEFAULT_INPUT_ID,
                id: 60,
                pitch: 60,
            });
            engine.handle(SynthEvent::On {
                input: crate::input::SECOND_INPUT_ID,
                id: 60,
                pitch: 60,
            });
            engine.handle(SynthEvent::Off {
                input: DEFAULT_INPUT_ID,
                id: 60,
            });
            for _ in 0..2000 {
                engine.next_sample();
            }
            assert!(
                selected_keyboard(&engine).is_active(),
                "Lower input must remain held in {mode:?}"
            );
            engine.handle(SynthEvent::Off {
                input: crate::input::SECOND_INPUT_ID,
                id: 60,
            });
            for _ in 0..2000 {
                engine.next_sample();
            }
            assert!(!selected_keyboard(&engine).is_active());
        }
    }

    #[test]
    fn held_keys_follow_routes_voice_mode_and_engine_changes_until_release() {
        let new_engine = || {
            LiveEngine::new(
                Waveform::Sine,
                VoiceMode::Polyphonic,
                8000,
                LoopMonitor::default(),
            )
        };
        let mut engine = new_engine();
        let mut settings = engine.instrument(1).unwrap().settings;
        engine.handle(SynthEvent::AddSynth(Instrument::new(2, settings)));
        engine.handle(SynthEvent::On {
            input: DEFAULT_INPUT_ID,
            id: 60,
            pitch: 72,
        });
        engine.handle(SynthEvent::NoteRoute {
            input: DEFAULT_INPUT_ID,
            synth_id: 2,
            enabled: true,
        });
        assert!(engine.live_synth_mut(2).unwrap().is_active());
        settings.mode = VoiceMode::Legato;
        engine.edit_synth(1, settings);
        for _ in 0..4000 {
            engine.next_sample();
        }
        assert!(engine.live_synth_mut(1).unwrap().is_active());
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        engine.handle(SynthEvent::ReplaceEngine(Box::new(new_engine()), tx));
        drop(rx.try_recv().unwrap());
        assert_eq!(engine.keys_held[0][60], Some(72));
        assert!(engine.live_synth_mut(1).unwrap().is_active());
        engine.handle(SynthEvent::Off {
            input: DEFAULT_INPUT_ID,
            id: 60,
        });
        for _ in 0..4000 {
            engine.next_sample();
        }
        assert!(!engine.live_synth_mut(1).unwrap().is_active());
    }

    #[test]
    fn note_patchbay_supports_fanout_and_repatching_releases_only_its_destination() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8000,
            LoopMonitor::default(),
        );
        engine.handle(SynthEvent::ConfigureInput {
            id: crate::input::SECOND_INPUT_ID,
            kind: InputKind::LowerKeys,
        });
        engine.handle(SynthEvent::NoteRoute {
            input: crate::input::SECOND_INPUT_ID,
            synth_id: 1,
            enabled: true,
        });
        engine.handle(SynthEvent::AddSynth(Instrument::new(
            2,
            engine.instrument(1).unwrap().settings,
        )));
        engine
            .configure_note_routes(&[
                NoteRoute {
                    input: DEFAULT_INPUT_ID,
                    synth_id: 1,
                },
                NoteRoute {
                    input: DEFAULT_INPUT_ID,
                    synth_id: 2,
                },
                NoteRoute {
                    input: crate::input::SECOND_INPUT_ID,
                    synth_id: 2,
                },
            ])
            .unwrap();
        engine.handle(SynthEvent::On {
            input: DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        engine.handle(SynthEvent::On {
            input: crate::input::SECOND_INPUT_ID,
            id: 60,
            pitch: 72,
        });
        assert!(engine.live_synth_mut(1).unwrap().is_active());
        assert!(engine.live_synth_mut(2).unwrap().is_active());
        engine.handle(SynthEvent::SelectSynth(2));
        engine.handle(SynthEvent::NoteRoute {
            input: DEFAULT_INPUT_ID,
            synth_id: 1,
            enabled: false,
        });
        engine.handle(SynthEvent::Off {
            input: DEFAULT_INPUT_ID,
            id: 60,
        });
        for _ in 0..2000 {
            engine.next_sample();
        }
        assert!(!engine.live_synth_mut(1).unwrap().is_active());
        assert!(engine.live_synth_mut(2).unwrap().is_active());
        engine.handle(SynthEvent::AllOff);
        for _ in 0..2000 {
            engine.next_sample();
        }
        assert!(!engine.live_synth_mut(2).unwrap().is_active());
    }

    #[test]
    fn each_track_records_only_its_input_including_notes_held_at_the_boundary() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8000,
            LoopMonitor::default(),
        );
        engine.handle(SynthEvent::ConfigureInput {
            id: crate::input::SECOND_INPUT_ID,
            kind: InputKind::LowerKeys,
        });
        engine.handle(SynthEvent::NoteRoute {
            input: crate::input::SECOND_INPUT_ID,
            synth_id: 1,
            enabled: true,
        });
        add_track(&mut engine, 2);
        engine.handle(SynthEvent::TrackInput {
            id: 2,
            input: Some(crate::input::SECOND_INPUT_ID),
        });
        engine.handle(SynthEvent::PlayLoop(LoopSettings {
            bpm: 300.0,
            beats: 1,
        }));
        engine.handle(SynthEvent::ArmTrack(1));
        engine.handle(SynthEvent::ArmTrack(2));
        engine.handle(SynthEvent::On {
            input: DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        engine.handle(SynthEvent::On {
            input: crate::input::SECOND_INPUT_ID,
            id: 60,
            pitch: 72,
        });
        for _ in 0..1600 {
            engine.next_sample();
        }
        // Input assignments cannot change during an active take.
        engine.handle(SynthEvent::TrackInput {
            id: 2,
            input: Some(DEFAULT_INPUT_ID),
        });
        assert_eq!(
            engine.track(2).unwrap().input,
            Some(crate::input::SECOND_INPUT_ID)
        );
        for _ in 0..400 {
            engine.next_sample();
        }
        engine.handle(SynthEvent::Off {
            input: DEFAULT_INPUT_ID,
            id: 60,
        });
        engine.handle(SynthEvent::Off {
            input: crate::input::SECOND_INPUT_ID,
            id: 60,
        });
        for _ in 400..1600 {
            engine.next_sample();
        }
        for (track_id, pitch) in [(1, 60), (2, 72)] {
            let events = engine.track(track_id).unwrap().looper.events();
            assert_eq!(events.len(), 2);
            assert_eq!(events[0].position_beats, 0.0);
            assert_eq!(
                events[0].event,
                LoopNoteEvent::On {
                    id: 60,
                    pitch,
                    velocity: Default::default()
                }
            );
            assert_eq!(events[1].event, LoopNoteEvent::Off { id: 60 });
        }
    }

    #[test]
    fn editing_one_synth_does_not_release_another_inputs_synth() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8000,
            LoopMonitor::default(),
        );
        engine.handle(SynthEvent::ConfigureInput {
            id: crate::input::SECOND_INPUT_ID,
            kind: InputKind::LowerKeys,
        });
        engine.handle(SynthEvent::NoteRoute {
            input: crate::input::SECOND_INPUT_ID,
            synth_id: 1,
            enabled: true,
        });
        engine.handle(SynthEvent::AddSynth(Instrument::new(
            2,
            engine.instrument(1).unwrap().settings,
        )));
        engine
            .configure_note_routes(&[
                NoteRoute {
                    input: DEFAULT_INPUT_ID,
                    synth_id: 1,
                },
                NoteRoute {
                    input: crate::input::SECOND_INPUT_ID,
                    synth_id: 2,
                },
            ])
            .unwrap();
        engine.handle(SynthEvent::On {
            input: DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        engine.handle(SynthEvent::On {
            input: crate::input::SECOND_INPUT_ID,
            id: 60,
            pitch: 72,
        });
        edit_selected(&mut engine, |settings| settings.mode = VoiceMode::Legato);
        for _ in 0..2000 {
            engine.next_sample();
        }
        assert!(engine.live_synth_mut(2).unwrap().is_active());
        engine.handle(SynthEvent::Off {
            input: crate::input::SECOND_INPUT_ID,
            id: 60,
        });
        for _ in 0..2000 {
            engine.next_sample();
        }
        assert!(!engine.live_synth_mut(2).unwrap().is_active());
    }

    #[test]
    fn held_input_limit_is_bounded_and_reported() {
        let monitor = LoopMonitor::default();
        let mut engine =
            LiveEngine::new(Waveform::Sine, VoiceMode::Monophonic, 8000, monitor.clone());
        engine.handle(SynthEvent::ConfigureInput {
            id: crate::input::SECOND_INPUT_ID,
            kind: InputKind::LowerKeys,
        });
        engine.handle(SynthEvent::NoteRoute {
            input: crate::input::SECOND_INPUT_ID,
            synth_id: 1,
            enabled: true,
        });
        for id in 0..=u8::MAX {
            engine.handle(SynthEvent::On {
                input: DEFAULT_INPUT_ID,
                id,
                pitch: 60,
            });
        }
        engine.handle(SynthEvent::On {
            input: crate::input::SECOND_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        engine.publish_status();
        assert!(monitor.read().input_note_limit_reached);
        assert!(engine.keys_held[crate::input::SECOND_INPUT_ID.index().unwrap()][60].is_none());
        engine.handle(SynthEvent::AllOff);
        engine.publish_status();
        assert!(!monitor.read().input_note_limit_reached);
    }

    #[test]
    fn mixer_routing_changes_hardware_outputs_without_touching_transport_or_notes() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        let (mut reference, _) = recorded(VoiceMode::Polyphonic);
        let events = engine.track(1).unwrap().looper.events_for_test();
        let mut config = MixerConfig::default();
        config.buses[0].outputs = [Some(4), Some(5)];
        let prepared = Mixer::prepare(config, 6).unwrap();
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        engine.handle(SynthEvent::SetMixer(prepared, sender));
        drop(receiver.try_recv().unwrap());
        for _ in 0..1600 {
            let expected = reference.next_sample();
            let mut frame = [99.0; 6];
            engine.next_frame(&mut frame);
            assert_eq!(frame, [0.0, 0.0, 0.0, expected, expected, 0.0]);
        }
        assert_eq!(engine.transport.position, reference.transport.position);
        assert_eq!(engine.track(1).unwrap().looper.events(), events);
    }

    #[test]
    fn tempo_changes_preserve_playback_phase_events_and_track_sync() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        add_track(&mut engine, 2);
        for _ in 0..400 {
            engine.next_sample();
        }
        let events = engine.track(1).unwrap().looper.events_for_test();
        engine.handle(SynthEvent::ArmTrack(2));
        engine.handle(SynthEvent::SetBpm(150.0));
        assert!(engine.transport.running);
        assert_eq!(engine.transport.position, 800);
        assert_eq!(engine.transport.length, 3200);
        assert_eq!(engine.track(1).unwrap().looper.events(), events);
        assert_eq!(engine.track(2).unwrap().looper.position(), 800);
        assert!(engine.track(2).unwrap().looper.armed());
        // The existing note keeps its pitch and stays held until beat 0.5.
        let frequency = engine
            .track(1)
            .unwrap()
            .playback
            .lowest_oscillator()
            .unwrap()
            .0;
        for _ in 0..800 {
            engine.next_sample();
        }
        assert_eq!(
            engine
                .track(1)
                .unwrap()
                .playback
                .lowest_oscillator()
                .unwrap()
                .0,
            frequency
        );
        for _ in 0..50 {
            engine.next_sample();
        }
        assert!(!engine.track(1).unwrap().playback.is_active());
        for _ in 1650..3200 {
            engine.next_sample();
        }
        assert_eq!(engine.transport.position, 0);
        assert_eq!(
            engine.track(2).unwrap().looper.state(),
            LoopState::Recording
        );
        engine.next_sample();
        assert!(engine.track(1).unwrap().playback.is_active());
        let position = engine.transport.position;
        engine.handle(SynthEvent::SetBpm(f64::NAN));
        engine.handle(SynthEvent::SetBpm(0.0));
        assert_eq!(engine.transport.position, position);
        assert_eq!(engine.transport.settings.bpm, 150.0);
    }

    #[test]
    fn tempo_can_change_during_recording_without_losing_held_notes() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8000,
            LoopMonitor::default(),
        );
        engine.handle(SynthEvent::PlayLoop(LoopSettings {
            bpm: 300.0,
            beats: 1,
        }));
        engine.handle(SynthEvent::ArmTrack(1));
        for _ in 0..2000 {
            engine.next_sample();
        }
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        engine.handle(SynthEvent::SetBpm(150.0));
        for _ in 0..400 {
            engine.next_sample();
        }
        engine.handle(SynthEvent::Off {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
        });
        engine.handle(SynthEvent::StopLoop);
        let events = engine.track(1).unwrap().looper.events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].position_beats, 0.25);
        assert_eq!(events[1].position_beats, 0.375);
    }

    #[test]
    fn click_solo_isolates_click_and_mute_wins_without_changing_timing() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        engine.handle(SynthEvent::SetClick(true));
        engine.handle(SynthEvent::SoloClick(true));
        let mut reference = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8000,
            LoopMonitor::default(),
        );
        reference.handle(SynthEvent::PlayLoop(engine.transport.settings));
        for _ in 0..1600 {
            assert_eq!(engine.next_sample(), reference.next_sample());
        }
        engine.handle(SynthEvent::SetClick(false));
        for _ in 0..1600 {
            assert_eq!(engine.next_sample(), 0.0);
        }
        engine.publish_status();
        assert!(engine.monitor.read().click_solo);
        assert!(!engine.monitor.read().click_enabled);
        assert_eq!(engine.transport.position, 0);
        // A soloed loop suppresses an enabled, unsoloed click.
        engine.handle(SynthEvent::SoloClick(false));
        engine.handle(SynthEvent::SetClick(true));
        engine.handle(SynthEvent::SoloTrack { id: 1, solo: true });
        let (mut loop_reference, _) = recorded(VoiceMode::Polyphonic);
        for _ in 0..1600 {
            assert_eq!(engine.next_sample(), loop_reference.next_sample());
        }
    }

    #[test]
    fn solo_gates_audio_without_changing_clock_and_supports_multiple_tracks() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        add_track(&mut engine, 2);
        let events = engine.track(1).unwrap().looper.events_for_test();
        engine.track_mut(2).unwrap().looper.restore(&events);
        let (mut reference, _) = recorded(VoiceMode::Polyphonic);
        engine.handle(SynthEvent::SoloTrack { id: 2, solo: true });
        for _ in 0..1600 {
            assert_eq!(engine.next_sample(), reference.next_sample());
        }
        engine.handle(SynthEvent::SoloTrack { id: 1, solo: true });
        for _ in 0..1600 {
            assert_eq!(engine.next_sample(), reference.next_sample() * 2.0);
        }
        engine.handle(SynthEvent::MuteTrack { id: 2, muted: true });
        for _ in 0..1600 {
            assert_eq!(engine.next_sample(), reference.next_sample());
        }
        engine.handle(SynthEvent::SoloTrack { id: 1, solo: false });
        for _ in 0..1600 {
            assert_eq!(engine.next_sample(), 0.0);
            reference.next_sample();
        }
        engine.handle(SynthEvent::SoloTrack { id: 2, solo: false });
        for _ in 0..1600 {
            assert_eq!(engine.next_sample(), reference.next_sample());
        }
        assert_eq!(engine.transport.position, reference.transport.position);
    }

    #[test]
    fn playback_snapshots_and_engine_replacement_preserve_recorded_playback() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        engine.handle(SynthEvent::StopLoop);
        let kind = crate::presets::InstrumentKind::Keys;
        edit_selected(&mut engine, |settings| *settings = kind.preset().settings);
        let settings = engine.transport.settings;
        engine.handle(SynthEvent::PlayLoop(settings));
        let expected: Vec<_> = (0..1600).map(|_| engine.next_sample()).collect();
        engine.handle(SynthEvent::StopLoop);
        let project = Box::new(crate::song::Song {
            version: config::PROJECT_FORMAT_VERSION,
            note_routes: None,
            inputs: None,
            sample_rate: 8000,
            settings,
            time_signature: Default::default(),
            tempo_changes: vec![],
            click_enabled: false,
            click_solo: false,
            selected_instrument: 1,
            instruments: vec![crate::instrument::Instrument {
                id: 1,
                name: "Original".into(),
                kind,
                drum_map: Vec::new(),
            }],
            tracks: vec![crate::song::SongTrack {
                audio: None,
                id: 1,
                instrument_id: 1,
                role: None,
                requires_polyphony: false,
                assignment_priority: 0,
                input: Some(DEFAULT_INPUT_ID),
                muted: false,
                solo: false,
                volume: 1.0,
                events: Vec::with_capacity(config::RECORDING_CAPACITY),
            }],
        });
        let snapshot = |engine: &mut LiveEngine| {
            let mut copy = project.clone();
            copy.tracks[0].events.reserve(config::RECORDING_CAPACITY);
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            engine.handle(SynthEvent::Snapshot(copy, tx));
            rx.try_recv().unwrap()
        };
        engine.handle(SynthEvent::PlayLoop(settings));
        engine.next_sample();
        let beat = engine.playback_beat();
        assert_eq!(snapshot(&mut engine).unwrap().tracks[0].events.len(), 2);
        assert_eq!(engine.playback_beat(), beat);
        assert!(engine.is_playing());
        engine.handle(SynthEvent::ArmTrack(1));
        assert!(snapshot(&mut engine).is_err());
        engine.handle(SynthEvent::StopLoop);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        engine.handle(SynthEvent::Snapshot(project, tx));
        let project = rx.try_recv().unwrap().unwrap();
        project.validate().unwrap();
        assert_eq!(project.tracks[0].events.len(), 2);
        let replacement = project
            .prepare_studio(None, 8000, engine.monitor.clone(), None)
            .unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        engine.handle(SynthEvent::ReplaceEngine(replacement, tx));
        drop(rx.try_recv().unwrap());
        engine.handle(SynthEvent::PlayLoop(settings));
        assert_eq!(
            expected,
            (0..1600).map(|_| engine.next_sample()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn custom_bass_octave_combines_with_keyboard_modifiers_and_keeps_releases_safe() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8_000,
            LoopMonitor::default(),
        );
        let bass = crate::presets::synth_presets()
            .into_iter()
            .find(|preset| preset.name == "Bass")
            .unwrap();
        assert_eq!(bass.settings.octave_shift, 0);
        let shift = -2;
        engine.handle(SynthEvent::EditSynth {
            id: engine.selected_synth,
            settings: Box::new(SynthSettings {
                octave_shift: shift,
                ..bass.settings
            }),
        });
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        let base = 440.0 * 2.0_f64.powf((60.0 + 12.0 * f64::from(shift) - 69.0) / 12.0);
        assert!((selected_keyboard(&engine).lowest_oscillator().unwrap().0 - base).abs() < 1e-9);
        engine.handle(SynthEvent::Off {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
        });
        // Shift is already represented by +12 in the incoming keyboard pitch.
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 72,
        });
        let upper = base * 2.0;
        assert!((selected_keyboard(&engine).lowest_oscillator().unwrap().0 - upper).abs() < 1e-9);
        engine.handle(SynthEvent::Off {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
        });
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 48,
        });
        let lower = base / 2.0;
        assert!((selected_keyboard(&engine).lowest_oscillator().unwrap().0 - lower).abs() < 1e-9);
        // A setting change leaves this held note's frequency alone.
        edit_selected(&mut engine, |settings| settings.octave_shift = 0);
        assert!((selected_keyboard(&engine).lowest_oscillator().unwrap().0 - lower).abs() < 1e-9);
        engine.handle(SynthEvent::Off {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
        });
        for _ in 0..1_000 {
            engine.next_sample();
        }
        assert!(!selected_keyboard(&engine).is_active());
    }

    #[test]
    fn recorded_pitch_stays_unshifted_and_playback_applies_the_current_synth_shift_once() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8_000,
            LoopMonitor::default(),
        );
        edit_selected(&mut engine, |settings| {
            settings.env = Adsr::new(0.0, 0.0, 1.0, 0.005)
        });
        edit_selected(&mut engine, |settings| settings.octave_shift = -1);
        engine.handle(SynthEvent::SetClick(false));
        engine.handle(SynthEvent::PlayLoop(LoopSettings {
            bpm: 300.0,
            beats: 1,
        }));
        engine.handle(SynthEvent::ArmTrack(1));
        for _ in 0..1_600 {
            engine.next_sample();
        }
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        for _ in 0..400 {
            engine.next_sample();
        }
        engine.handle(SynthEvent::Off {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
        });
        for _ in 400..1_600 {
            engine.next_sample();
        }
        let events = engine.track(1).unwrap().looper.events_for_test();
        assert!(matches!(
            events[0].event,
            LoopNoteEvent::On {
                id: 60,
                pitch: 60,
                ..
            }
        ));
        engine.next_sample();
        let c3 = 440.0 * 2.0_f64.powf((48.0 - 69.0) / 12.0);
        assert_eq!(
            engine
                .track(1)
                .unwrap()
                .playback
                .lowest_oscillator()
                .unwrap()
                .0,
            c3
        );
        edit_selected(&mut engine, |settings| settings.octave_shift = 1);
        for _ in 1..1_600 {
            engine.next_sample();
        }
        engine.next_sample();
        let c5 = 440.0 * 2.0_f64.powf((72.0 - 69.0) / 12.0);
        assert_eq!(
            engine
                .track(1)
                .unwrap()
                .playback
                .lowest_oscillator()
                .unwrap()
                .0,
            c5
        );
        assert_eq!(engine.track(1).unwrap().looper.events_for_test(), events);
    }

    #[test]
    fn applying_a_preset_changes_only_its_instrument_without_stopping_transport() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        let (mut reference, _) = recorded(VoiceMode::Polyphonic);
        engine.handle(SynthEvent::AddSynth(Instrument::new(
            2,
            engine.instrument(1).unwrap().settings,
        )));
        engine.handle(SynthEvent::SelectSynth(2));
        add_track(&mut engine, 2);
        engine.handle(SynthEvent::TrackSynth { id: 2, synth_id: 2 });
        let preset = crate::presets::synth_presets()
            .into_iter()
            .find(|preset| preset.name == "Bass")
            .unwrap();
        engine.handle(SynthEvent::EditSynth {
            id: engine.selected_synth,
            settings: Box::new(preset.settings),
        });
        assert_eq!(engine.instrument(2).unwrap().settings, preset.settings);
        assert_eq!(
            engine.track(2).unwrap().playback.envelope(),
            preset.settings.env
        );
        assert_eq!(
            engine.instrument(1).unwrap().settings,
            reference.instrument(1).unwrap().settings
        );
        assert!(engine.transport.running);
        for _ in 0..1_600 {
            assert_eq!(engine.next_sample(), reference.next_sample());
        }
        assert_eq!(engine.transport.position, reference.transport.position);
    }

    #[test]
    fn multiple_tracks_share_one_synths_settings_without_affecting_other_synths() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        let (mut reference, _) = recorded(VoiceMode::Polyphonic);
        let noise = SynthSettings {
            amplitude: crate::config::LIVE_NOTE_AMPLITUDE,
            filter: Default::default(),
            body_resonance: 0,
            formants: None,
            phrase: None,
            oscillators: Waveform::WhiteNoise.into(),
            octave_shift: 0,
            mode: VoiceMode::Polyphonic,
            env: Adsr::new(0.0, 0.1, 0.0, 0.03),
        };
        engine.handle(SynthEvent::AddSynth(Instrument::new(2, noise)));
        engine.handle(SynthEvent::SelectSynth(2));
        for id in 2..=4 {
            let mut track = LoopTrack::new(id, noise.oscillators, noise.mode, noise.env, 8_000);
            track.synth_id = 2;
            engine.monitor.register_track(id);
            engine.handle(SynthEvent::AddTrack(track));
        }
        let edited = Adsr::new(0.0, 0.15, 0.0, 0.06);
        edit_selected(&mut engine, |settings| settings.env = edited);
        engine.handle(SynthEvent::SetWaveform(Waveform::FilteredNoise));
        edit_selected(&mut engine, |settings| {
            settings.mode = VoiceMode::Monophonic
        });
        assert!(engine.transport.running);
        assert_eq!(
            engine
                .instrument(1)
                .unwrap()
                .settings
                .oscillators
                .first_waveform(),
            Waveform::Sine
        );
        assert_eq!(
            engine
                .instrument(2)
                .unwrap()
                .settings
                .oscillators
                .first_waveform(),
            Waveform::FilteredNoise
        );
        for id in 2..=4 {
            assert_eq!(engine.track(id).unwrap().playback.envelope(), edited);
        }
        assert_eq!(
            engine.track(1).unwrap().playback.envelope(),
            reference.track(1).unwrap().playback.envelope()
        );
        // Editing the noise instrument does not alter the already playing pitched track.
        for _ in 0..1_600 {
            assert_eq!(engine.next_sample(), reference.next_sample());
        }
        engine.handle(SynthEvent::SelectSynth(1));
        assert_eq!(
            engine
                .instrument(engine.selected_synth)
                .unwrap()
                .settings
                .oscillators
                .first_waveform(),
            Waveform::Sine
        );
        assert_eq!(
            selected_keyboard(&engine).voice_mode(),
            VoiceMode::Polyphonic
        );
    }

    #[test]
    fn track_routing_changes_sound_settings_without_changing_the_shared_clock() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        let settings = SynthSettings {
            amplitude: crate::config::LIVE_NOTE_AMPLITUDE,
            filter: Default::default(),
            body_resonance: 0,
            formants: None,
            phrase: None,
            oscillators: Waveform::FilteredNoise.into(),
            octave_shift: 0,
            mode: VoiceMode::Polyphonic,
            env: Adsr::new(0.0, 0.1, 0.0, 0.03),
        };
        engine.handle(SynthEvent::AddSynth(Instrument::new(2, settings)));
        for _ in 0..317 {
            engine.next_sample();
        }
        let position = engine.transport.position;
        let events = engine.track(1).unwrap().looper.events_for_test();
        engine.handle(SynthEvent::TrackSynth { id: 1, synth_id: 2 });
        assert_eq!(engine.transport.position, position);
        assert_eq!(engine.track(1).unwrap().synth_id, 2);
        assert_eq!(engine.track(1).unwrap().playback.envelope(), settings.env);
        assert_eq!(engine.track(1).unwrap().looper.events_for_test(), events);
        engine.handle(SynthEvent::TrackSynth {
            id: 1,
            synth_id: 254,
        });
        assert_eq!(engine.track(1).unwrap().synth_id, 2);
        // Arming a routed track also selects its instrument for live playing.
        engine.handle(SynthEvent::ArmTrack(1));
        assert_eq!(engine.selected_synth, 2);
        for _ in 317..1_600 {
            assert!(engine.next_sample().is_finite());
        }
        assert_eq!(
            engine.track(1).unwrap().looper.state(),
            LoopState::Recording
        );
    }

    #[test]
    fn selecting_a_synth_for_editing_does_not_change_note_routes_or_key_ownership() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8_000,
            LoopMonitor::default(),
        );
        engine.handle(SynthEvent::ConfigureInput {
            id: crate::input::SECOND_INPUT_ID,
            kind: InputKind::LowerKeys,
        });
        engine.handle(SynthEvent::NoteRoute {
            input: crate::input::SECOND_INPUT_ID,
            synth_id: 1,
            enabled: true,
        });
        engine.handle(SynthEvent::AddSynth(Instrument::new(
            2,
            SynthSettings {
                amplitude: crate::config::LIVE_NOTE_AMPLITUDE,
                filter: Default::default(),
                body_resonance: 0,
                formants: None,
                phrase: None,
                oscillators: Waveform::Triangle.into(),
                octave_shift: 0,
                mode: VoiceMode::Legato,
                env: Adsr::default(),
            },
        )));
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        for _ in 0..100 {
            engine.next_sample();
        }
        engine.handle(SynthEvent::SelectSynth(2));
        assert!(engine.keys_held[DEFAULT_INPUT_ID.index().unwrap()][60].is_some());
        assert!(
            engine
                .instrument(1)
                .unwrap()
                .keyboard
                .as_ref()
                .unwrap()
                .is_active()
        );
        assert!(!selected_keyboard(&engine).is_active());
        engine.handle(SynthEvent::NoteRoute {
            input: crate::input::SECOND_INPUT_ID,
            synth_id: 1,
            enabled: false,
        });
        engine.handle(SynthEvent::NoteRoute {
            input: crate::input::SECOND_INPUT_ID,
            synth_id: 2,
            enabled: true,
        });
        engine.handle(SynthEvent::On {
            input: crate::input::SECOND_INPUT_ID,
            id: 60,
            pitch: 72,
        });
        for _ in 0..100 {
            assert!(engine.next_sample().is_finite());
        }
        engine.handle(SynthEvent::Off {
            input: DEFAULT_INPUT_ID,
            id: 60,
        });
        engine.handle(SynthEvent::Off {
            input: crate::input::SECOND_INPUT_ID,
            id: 60,
        });
        for _ in 0..2_000 {
            engine.next_sample();
        }
        assert!(!selected_keyboard(&engine).is_active());
        assert!(
            !engine
                .instrument(1)
                .unwrap()
                .keyboard
                .as_ref()
                .unwrap()
                .is_active()
        );
        engine.handle(SynthEvent::SelectSynth(1));
        assert_eq!(
            engine
                .instrument(engine.selected_synth)
                .unwrap()
                .settings
                .oscillators
                .first_waveform(),
            Waveform::Sine
        );
    }

    fn add_track(engine: &mut LiveEngine, id: u8) {
        engine.monitor.register_track(id);
        let settings = engine.instrument(engine.selected_synth).unwrap().settings;
        let track = LoopTrack::new(
            id,
            settings.oscillators,
            settings.mode,
            settings.env,
            engine.sample_rate,
        );
        engine.handle(SynthEvent::AddTrack(track));
    }

    #[test]
    fn new_tracks_join_the_shared_clock_and_arm_on_the_same_boundary() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8_000,
            LoopMonitor::default(),
        );
        engine.handle(SynthEvent::PlayLoop(LoopSettings {
            bpm: 123.4,
            beats: 3,
        }));
        for _ in 0..731 {
            engine.next_sample();
        }
        for id in 2..=40 {
            add_track(&mut engine, id);
        }
        assert_eq!(engine.transport.position, 731);
        for id in 1..=40 {
            let track = engine.track(id).unwrap();
            assert_eq!(track.looper.position(), engine.transport.position);
            assert_eq!(track.looper.length(), engine.transport.length);
            engine.handle(SynthEvent::ArmTrack(id));
        }
        let remaining = engine.transport.length - engine.transport.position;
        for _ in 0..remaining {
            engine.next_sample();
        }
        for id in 1..=40 {
            let track = engine.track(id).unwrap();
            assert_eq!(track.looper.state(), LoopState::Recording);
            assert_eq!(track.looper.position(), 0);
        }
        for _ in 0..engine.transport.length {
            engine.next_sample();
        }
        for id in 1..=40 {
            assert_eq!(engine.track(id).unwrap().looper.state(), LoopState::Playing);
            assert_eq!(engine.track(id).unwrap().looper.position(), 0);
        }
    }

    #[test]
    fn recording_a_second_track_preserves_the_first_take_and_playback() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        let first_events = engine.track(1).unwrap().looper.events_for_test();
        for _ in 0..317 {
            engine.next_sample();
        }
        add_track(&mut engine, 2);
        engine.handle(SynthEvent::ArmTrack(2));
        for _ in 317..1_600 {
            engine.next_sample();
        }
        assert_eq!(engine.track(1).unwrap().looper.state(), LoopState::Playing);
        assert_eq!(
            engine.track(2).unwrap().looper.state(),
            LoopState::Recording
        );
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 67,
        });
        for _ in 0..400 {
            engine.next_sample();
        }
        engine.handle(SynthEvent::Off {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
        });
        for _ in 400..1_600 {
            engine.next_sample();
        }
        assert_eq!(
            engine.track(1).unwrap().looper.events_for_test(),
            first_events
        );
        assert_eq!(engine.track(2).unwrap().looper.state(), LoopState::Playing);
        assert_eq!(engine.track(2).unwrap().looper.events_for_test().len(), 2);
        engine.handle(SynthEvent::MuteTrack { id: 1, muted: true });
        engine.handle(SynthEvent::MuteTrack { id: 2, muted: true });
        for _ in 0..1_600 {
            assert_eq!(engine.next_sample(), 0.0);
        }
        engine.handle(SynthEvent::MuteTrack {
            id: 2,
            muted: false,
        });
        assert!((0..100).any(|_| engine.next_sample() != 0.0));
        // Muting did not reset or suspend either track's clock.
        assert_eq!(
            engine.track(1).unwrap().looper.position(),
            engine.track(2).unwrap().looper.position()
        );
    }

    #[test]
    fn deletion_keeps_stable_ids_and_reclaims_storage_outside_audio() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        add_track(&mut engine, 2);
        engine.next_sample();
        let position = engine.transport.position;
        engine.monitor.remove_track(1);
        engine.handle(SynthEvent::DeleteTrack(1));
        assert!(engine.track(1).is_none());
        assert!(engine.track(2).is_some());
        assert_eq!(engine.transport.position, position);
        for _ in 0..100 {
            engine.next_sample();
        }
        engine.publish_status();
        assert!(engine.monitor.retired.lock().unwrap().is_some());
        engine.monitor.read();
        assert!(engine.monitor.retired.lock().unwrap().is_none());
        add_track(&mut engine, 3);
        engine.handle(SynthEvent::TrackVolume {
            id: 3,
            volume: 0.25,
        });
        assert_eq!(engine.track(3).unwrap().volume, 0.25);
        assert_eq!(engine.track(2).unwrap().volume, 1.0);
        engine.handle(SynthEvent::DeleteTrack(2));
        engine.handle(SynthEvent::DeleteTrack(3));
        assert!(engine.tracks.is_none());
        engine.handle(SynthEvent::StopLoop);
        for _ in 0..100 {
            engine.next_sample();
        }
        assert_eq!(engine.next_sample(), 0.0);
    }

    #[test]
    fn track_volume_changes_only_that_tracks_contribution() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        let (mut reference, _) = recorded(VoiceMode::Polyphonic);
        engine.handle(SynthEvent::TrackVolume {
            id: 1,
            volume: 0.25,
        });
        for _ in 0..1_600 {
            assert!((engine.next_sample() - reference.next_sample() * 0.25).abs() < 0.000001);
        }
    }

    #[test]
    fn play_starts_click_and_held_notes_are_recorded_at_the_armed_boundary() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8_000,
            LoopMonitor::default(),
        );
        engine.handle(SynthEvent::PlayLoop(LoopSettings {
            bpm: 300.0,
            beats: 1,
        }));
        let click: Vec<_> = (0..100).map(|_| engine.next_sample()).collect();
        assert!(click.iter().any(|sample| *sample != 0.0));
        engine.handle(SynthEvent::SetClick(false));
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        engine.handle(SynthEvent::ArmTrack(1));
        for _ in 0..1_499 {
            engine.next_sample();
        }
        assert_eq!(engine.track(1).unwrap().looper.state(), LoopState::Playing);
        engine.next_sample();
        assert_eq!(
            engine.track(1).unwrap().looper.state(),
            LoopState::Recording
        );
        assert_eq!(engine.track(1).unwrap().looper.position(), 0);
        for _ in 0..100 {
            engine.next_sample();
        }
        engine.handle(SynthEvent::Off {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
        });
        for _ in 0..1_500 {
            engine.next_sample();
        }
        assert_eq!(engine.track(1).unwrap().looper.state(), LoopState::Playing);
        assert!(matches!(
            engine.track_mut(1).unwrap().looper.next_event(),
            Some(LoopNoteEvent::On {
                id: 60,
                pitch: 60,
                ..
            })
        ));
    }

    fn recorded(mode: VoiceMode) -> (LiveEngine, Vec<f32>) {
        let mut engine = LiveEngine::new(Waveform::Sine, mode, 8_000, LoopMonitor::default());
        edit_selected(&mut engine, |settings| {
            settings.env = Adsr::new(0.0, 0.0, 1.0, 0.005)
        });
        engine.handle(SynthEvent::PlayLoop(LoopSettings {
            bpm: 300.0,
            beats: 1,
        }));
        engine.handle(SynthEvent::SetClick(false));
        engine.handle(SynthEvent::ArmTrack(1));
        for _ in 0..1_600 {
            engine.next_sample();
        }
        assert_eq!(
            engine.track(1).unwrap().looper.state(),
            LoopState::Recording
        );
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        let mut take = Vec::new();
        for position in 0..1_600 {
            if position == 800 {
                engine.handle(SynthEvent::Off {
                    input: crate::input::DEFAULT_INPUT_ID,
                    id: 60,
                });
            }
            take.push(engine.next_sample());
        }
        assert_eq!(engine.track(1).unwrap().looper.state(), LoopState::Playing);
        assert_eq!(engine.track(1).unwrap().looper.position(), 0);
        (engine, take)
    }

    #[test]
    fn audio_repeats_the_take_at_exact_boundaries_in_every_voice_mode() {
        for mode in [
            VoiceMode::Polyphonic,
            VoiceMode::Monophonic,
            VoiceMode::Legato,
        ] {
            let (mut engine, take) = recorded(mode);
            for _ in 0..3 {
                let playback: Vec<_> = (0..1_600).map(|_| engine.next_sample()).collect();
                assert_eq!(take, playback);
                assert_eq!(engine.track(1).unwrap().looper.position(), 0);
            }
            engine.handle(SynthEvent::StopLoop);
            for _ in 0..50 {
                engine.next_sample();
            }
            assert_eq!(engine.next_sample(), 0.0);
            assert_eq!(engine.track(1).unwrap().looper.state(), LoopState::Stopped);
        }
    }

    #[test]
    fn live_key_releases_and_focus_loss_do_not_stop_the_loop() {
        let (mut engine, _) = recorded(VoiceMode::Polyphonic);
        let (mut reference, _) = recorded(VoiceMode::Polyphonic);
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 72,
        });
        for _ in 0..100 {
            engine.next_sample();
            reference.next_sample();
        }
        engine.handle(SynthEvent::Off {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
        });
        engine.handle(SynthEvent::AllOff);
        for _ in 0..50 {
            engine.next_sample();
            reference.next_sample();
        }
        for _ in 0..1_600 {
            assert_eq!(engine.next_sample(), reference.next_sample());
        }
        assert_eq!(engine.track(1).unwrap().looper.state(), LoopState::Playing);
    }

    #[test]
    fn click_is_not_recorded_and_muting_it_does_not_reset_the_clock() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8_000,
            LoopMonitor::default(),
        );
        engine.handle(SynthEvent::SetClick(true));
        engine.handle(SynthEvent::PlayLoop(LoopSettings {
            bpm: 300.0,
            beats: 1,
        }));
        engine.handle(SynthEvent::ArmTrack(1));
        for _ in 0..1_600 {
            engine.next_sample();
        }
        let take: Vec<_> = (0..1_600).map(|_| engine.next_sample()).collect();
        assert!(take.iter().any(|sample| *sample != 0.0));
        for _ in 0..17 {
            engine.next_sample();
        }
        let position = engine.track(1).unwrap().looper.position();
        engine.handle(SynthEvent::SetClick(false));
        assert_eq!(engine.track(1).unwrap().looper.position(), position);
        for _ in 0..3_200 {
            assert_eq!(engine.next_sample(), 0.0);
        }
        engine.handle(SynthEvent::Shutdown);
        assert_eq!(engine.track(1).unwrap().looper.state(), LoopState::Stopped);
    }

    #[test]
    fn invalid_settings_are_rejected_and_settings_stay_fixed_while_running() {
        let mut engine = LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8_000,
            LoopMonitor::default(),
        );
        engine.handle(SynthEvent::PlayLoop(LoopSettings {
            bpm: f64::NAN,
            beats: 0,
        }));
        assert_eq!(engine.track(1).unwrap().looper.state(), LoopState::Stopped);
        let settings = LoopSettings {
            bpm: 123.4,
            beats: 3,
        };
        engine.handle(SynthEvent::PlayLoop(settings));
        engine.next_sample();
        engine.handle(SynthEvent::PlayLoop(LoopSettings::default()));
        assert_eq!(engine.track(1).unwrap().looper.settings(), settings);
        assert_eq!(engine.track(1).unwrap().looper.position(), 1);
    }
}
