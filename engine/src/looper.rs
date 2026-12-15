use crate::config;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopState {
    Stopped,
    Recording,
    Playing,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LoopSettings {
    pub bpm: f64,
    pub beats: u32,
}

impl Default for LoopSettings {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            beats: 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopSettingsError {
    Bpm,
    Beats,
}

impl std::fmt::Display for LoopSettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bpm => write!(f, "BPM must be {}–{}", config::MIN_BPM, config::MAX_BPM),
            Self::Beats => write!(
                f,
                "Loop length must be {}–{} beats",
                config::MIN_LOOP_BEATS,
                config::MAX_LOOP_BEATS
            ),
        }
    }
}

impl std::error::Error for LoopSettingsError {}

impl LoopSettings {
    pub fn validate(&self) -> Result<(), LoopSettingsError> {
        if !(config::MIN_BPM..=config::MAX_BPM).contains(&self.bpm) {
            return Err(LoopSettingsError::Bpm);
        }
        if !(config::MIN_LOOP_BEATS..=config::MAX_LOOP_BEATS).contains(&self.beats) {
            return Err(LoopSettingsError::Beats);
        }
        Ok(())
    }

    pub fn is_valid(&self) -> bool {
        self.validate().is_ok()
    }

    pub fn length_samples(&self, sample_rate: u32) -> usize {
        assert!(self.bpm.is_finite() && self.bpm > 0.0);
        assert!(self.beats > 0);
        assert!(sample_rate > 0);

        let seconds = self.beats as f64 * 60.0 / self.bpm;
        (seconds * sample_rate as f64).round().max(1.0) as usize
    }
}

/// MIDI note-on velocity. A missing velocity means the original full level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "u8")]
pub struct Velocity(u8);

impl Velocity {
    pub const MAX: u8 = 127;

    pub fn new(value: u8) -> Option<Self> {
        (1..=Self::MAX).contains(&value).then_some(Self(value))
    }

    pub fn value(self) -> u8 {
        self.0
    }

    pub fn gain(self) -> f64 {
        f64::from(self.0) / f64::from(Self::MAX)
    }

    fn is_full(&self) -> bool {
        self.0 == Self::MAX
    }
}

impl TryFrom<u8> for Velocity {
    type Error = &'static str;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("Velocity must be 1–127")
    }
}

impl Default for Velocity {
    fn default() -> Self {
        Self(Self::MAX)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum LoopNoteEvent {
    On {
        id: u8,
        pitch: u8,
        #[serde(default, skip_serializing_if = "Velocity::is_full")]
        velocity: Velocity,
    },
    Off {
        id: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RecordedEvent {
    pub position_beats: f64,
    pub event: LoopNoteEvent,
}

/// Count written attacks, grouping chord notes even if off events intervene.
#[derive(Default)]
struct NoteGroups {
    last: Option<f64>,
    current: usize,
}

impl NoteGroups {
    fn observe(&mut self, event: &RecordedEvent) {
        if matches!(event.event, LoopNoteEvent::On { .. }) {
            if self.last.is_some_and(|b| b != event.position_beats) {
                self.current += 1;
            }
            self.last = Some(event.position_beats);
        }
    }
}

pub struct Looper {
    groups: NoteGroups,
    pub(crate) tempo: crate::tempo::TempoMap,
    state: LoopState,
    settings: LoopSettings,
    position_samples: usize,
    length_samples: usize,
    sample_rate: u32,
    events: Vec<RecordedEvent>,
    next_event_idx: usize,
    held_notes: [bool; config::NOTE_ID_COUNT],
    armed: bool,
    recording_full: bool,
}

impl Looper {
    pub fn new(settings: LoopSettings, sample_rate: u32) -> Self {
        Self {
            tempo: Default::default(),
            state: LoopState::Stopped,
            settings,
            position_samples: 0,
            length_samples: settings.length_samples(sample_rate),
            sample_rate,
            events: Vec::with_capacity(config::RECORDING_CAPACITY),
            groups: Default::default(),
            next_event_idx: 0,
            held_notes: [false; config::NOTE_ID_COUNT],
            armed: false,
            recording_full: false,
        }
    }

    pub fn events(&self) -> &[RecordedEvent] {
        &self.events
    }

    pub fn restore(&mut self, events: &[RecordedEvent]) {
        self.events.clear();
        self.events.extend_from_slice(events);
    }

    #[cfg(test)]
    pub fn events_for_test(&self) -> Vec<RecordedEvent> {
        self.events.clone()
    }

    pub fn record_event(&mut self, event: LoopNoteEvent) {
        if self.state != LoopState::Recording {
            return;
        }

        match event {
            LoopNoteEvent::On { id, .. } => {
                if self.held_notes[id as usize] {
                    return;
                }
                if self.events.len() >= config::MAX_RECORDED_EVENTS {
                    self.recording_full = true;
                    return;
                }
            }
            LoopNoteEvent::Off { id } => {
                if !self.held_notes[id as usize] {
                    return;
                }
            }
        }
        self.events.push(RecordedEvent {
            position_beats: self.sample_to_beats(self.position_samples),
            event,
        });

        match event {
            LoopNoteEvent::On { id, .. } => {
                self.held_notes[id as usize] = true;
            }
            LoopNoteEvent::Off { id } => {
                self.held_notes[id as usize] = false;
            }
        }
    }

    pub fn configure(&mut self, settings: LoopSettings, sample_rate: u32) {
        assert_eq!(self.state, LoopState::Stopped);
        if self.settings.beats != settings.beats {
            self.events.clear();
            self.recording_full = false;
        }
        self.sample_rate = sample_rate;
        self.settings = settings;
        self.length_samples = self.tempo.length_samples(settings, sample_rate);
    }

    pub fn set_bpm(&mut self, bpm: f64, position: usize, sample_rate: u32) {
        self.settings.bpm = bpm;
        self.sample_rate = sample_rate;
        self.length_samples = self.tempo.length_samples(self.settings, sample_rate);
        self.position_samples = position;
        // Keep the playback cursor and held notes: already played events must not retrigger.
    }

    pub fn state(&self) -> LoopState {
        self.state
    }
    #[cfg(test)]
    pub fn position(&self) -> usize {
        self.position_samples
    }
    #[cfg(test)]
    pub fn length(&self) -> usize {
        self.length_samples
    }
    pub fn settings(&self) -> LoopSettings {
        self.settings
    }

    pub fn recording_full(&self) -> bool {
        self.recording_full
    }

    pub fn armed(&self) -> bool {
        self.armed
    }

    pub fn play(&mut self) {
        if self.state == LoopState::Stopped {
            self.position_samples = 0;
            self.next_event_idx = 0;
            self.groups = Default::default();
            self.armed = false;
            self.state = LoopState::Playing;
        }
    }

    pub fn arm_recording(&mut self) {
        if self.state == LoopState::Playing {
            self.armed = true;
        }
    }

    pub fn start_recording(&mut self) {
        self.armed = false;
        self.events.clear();
        self.recording_full = false;
        self.held_notes.fill(false);
        self.position_samples = 0;
        self.next_event_idx = 0;
        self.groups = Default::default();
        self.state = LoopState::Recording;
    }

    fn finish_recording(&mut self, end_sample: usize) {
        for id in 0..self.held_notes.len() {
            if self.held_notes[id] {
                self.events.push(RecordedEvent {
                    position_beats: self.sample_to_beats(end_sample),
                    event: LoopNoteEvent::Off { id: id as u8 },
                });
                self.held_notes[id] = false;
            }
        }
    }

    pub fn stop(&mut self) {
        if self.state == LoopState::Recording {
            self.finish_recording(self.position_samples);
        }
        self.armed = false;
        self.position_samples = 0;
        self.next_event_idx = 0;
        self.groups = Default::default();
        self.state = LoopState::Stopped;
    }

    #[cfg(test)]
    pub fn advance(&mut self) {
        if self.state == LoopState::Stopped {
            return;
        }
        let next = self.position_samples + 1;
        let wrapped = next >= self.length_samples;
        self.follow_transport(if wrapped { 0 } else { next }, wrapped);
    }

    pub fn follow_transport(&mut self, position: usize, wrapped: bool) {
        if self.state == LoopState::Stopped {
            return;
        }
        if wrapped {
            if self.state == LoopState::Recording {
                self.finish_recording(self.length_samples - 1);
                self.state = LoopState::Playing;
            } else if self.armed {
                self.start_recording();
            }
            self.next_event_idx = 0;
            self.groups = Default::default();
        }
        self.position_samples = position;
    }

    fn sample_to_beats(&self, position: usize) -> f64 {
        // The transport rounds loop length to whole samples. Clamp the last sample
        // just below the end beat if that rounding places it on the boundary.
        self.tempo
            .beat_at(
                position as f64 / f64::from(self.sample_rate),
                self.settings.bpm,
            )
            .min(f64::from(self.settings.beats).next_down())
            .max(self.events.last().map_or(0.0, |e| e.position_beats))
    }

    /// Events on the next frame are still pending, including beat zero after a wrap.
    pub(crate) fn seek_playback(&mut self, clock: &crate::transport::Transport) {
        self.settings = clock.settings;
        self.tempo = clock.tempo.clone();
        self.position_samples = clock.position;
        self.length_samples = clock.length;
        self.next_event_idx = self.events.partition_point(|e| {
            self.tempo
                .sample_at(e.position_beats, self.settings.bpm, self.sample_rate)
                .min(self.length_samples - 1)
                < self.position_samples
        });
        self.groups = Default::default();
        for event in &self.events[..self.next_event_idx] {
            self.groups.observe(event);
        }
    }

    pub(crate) fn group(&self) -> Option<usize> {
        self.groups.last.map(|_| self.groups.current)
    }

    /// Reconstruct active presses in playing order for last-note priority.
    pub(crate) fn playing_notes(
        &self,
        out: &mut [(u8, u8, Velocity, usize); config::NOTE_ID_COUNT],
    ) -> usize {
        let mut len = 0;
        let mut groups = NoteGroups::default();
        for recorded in &self.events[..self.next_event_idx] {
            groups.observe(recorded);
            match recorded.event {
                LoopNoteEvent::On {
                    id,
                    pitch,
                    velocity,
                } => {
                    out[len] = (id, pitch, velocity, groups.current);
                    len += 1;
                }
                LoopNoteEvent::Off { id } => {
                    if let Some(i) = out[..len].iter().position(|n| n.0 == id) {
                        out.copy_within(i + 1..len, i);
                        len -= 1;
                    }
                }
            }
        }
        len
    }

    pub fn next_event(&mut self) -> Option<LoopNoteEvent> {
        if self.state != LoopState::Playing {
            return None;
        }

        let recorded = self.events.get(self.next_event_idx)?;

        let event_sample =
            self.tempo
                .sample_at(recorded.position_beats, self.settings.bpm, self.sample_rate);
        let event_sample = event_sample.min(self.length_samples - 1);
        if event_sample > self.position_samples {
            return None;
        }

        self.groups.observe(recorded);
        self.next_event_idx += 1;
        Some(recorded.event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_and_playback_use_the_same_tempo_map() {
        let settings = LoopSettings {
            bpm: 120.0,
            beats: 4,
        };
        let mut looper = Looper::new(settings, 100);
        looper.tempo = crate::tempo::TempoMap::new(&[crate::tempo::TempoChange {
            position_beats: 2.0,
            bpm: 60.0,
        }]);
        looper.configure(settings, 100);
        looper.start_recording();
        let on = LoopNoteEvent::On {
            id: 1,
            pitch: 60,
            velocity: Default::default(),
        };
        let off = LoopNoteEvent::Off { id: 1 };
        looper.follow_transport(75, false);
        looper.record_event(on);
        looper.follow_transport(200, false);
        looper.record_event(off);
        assert_eq!(looper.events()[0].position_beats, 1.5);
        assert_eq!(looper.events()[1].position_beats, 3.0);
        looper.stop();
        looper.tempo.set_percent(50);
        looper.configure(settings, 100);
        looper.play();
        for position in 0..600 {
            assert_eq!(
                looper.next_event(),
                match position {
                    150 => Some(on),
                    400 => Some(off),
                    _ => None,
                }
            );
            looper.advance();
        }
        assert_eq!(looper.position_samples, 0);
    }

    #[test]
    fn dropped_presses_report_full_until_a_new_take_starts() {
        let mut looper = Looper::new(LoopSettings::default(), 8000);
        looper.start_recording();
        for _ in 0..config::MAX_RECORDED_EVENTS / 2 {
            looper.record_event(LoopNoteEvent::On {
                id: 0,
                pitch: 60,
                velocity: Default::default(),
            });
            looper.record_event(LoopNoteEvent::Off { id: 0 });
        }
        looper.record_event(LoopNoteEvent::On {
            id: 1,
            pitch: 60,
            velocity: Default::default(),
        });
        assert!(looper.recording_full());
        looper.stop();
        assert!(looper.recording_full());
        looper.start_recording();
        assert!(!looper.recording_full());
    }

    #[test]
    fn full_recording_has_reserved_space_to_release_every_held_key() {
        let mut looper = Looper::new(LoopSettings::default(), 8000);
        let capacity = looper.events.capacity();
        looper.start_recording();
        for _ in 0..(config::MAX_RECORDED_EVENTS - config::NOTE_ID_COUNT) / 2 {
            looper.record_event(LoopNoteEvent::On {
                id: 0,
                pitch: 60,
                velocity: Default::default(),
            });
            looper.record_event(LoopNoteEvent::Off { id: 0 });
        }
        for id in 0..=u8::MAX {
            looper.record_event(LoopNoteEvent::On {
                id,
                pitch: 60,
                velocity: Default::default(),
            });
        }
        assert_eq!(looper.events.len(), config::MAX_RECORDED_EVENTS);
        looper.stop();
        assert_eq!(looper.events.len(), config::RECORDING_CAPACITY);
        assert_eq!(looper.events.capacity(), capacity);
        assert!(looper.held_notes.iter().all(|v| !*v));
    }

    #[test]
    fn fractional_beats_preserve_performance_across_tempo_and_device_changes() {
        let settings = LoopSettings {
            bpm: 137.3,
            beats: 1,
        };
        let mut looper = Looper::new(settings, 44100);
        looper.start_recording();
        for _ in 0..7 {
            looper.advance();
        }
        looper.record_event(LoopNoteEvent::On {
            id: 60,
            pitch: 60,
            velocity: Default::default(),
        });
        for _ in 7..19 {
            looper.advance();
        }
        looper.record_event(LoopNoteEvent::Off { id: 60 });
        looper.stop();
        let original = looper.events_for_test();
        assert_eq!(original[0].position_beats, 7.0 / 44100.0 * 137.3 / 60.0);
        for (bpm, rate) in [(137.3, 44100), (77.7, 48000), (300.0, 8000), (137.3, 44100)] {
            looper.configure(LoopSettings { bpm, beats: 1 }, rate);
            assert_eq!(looper.events(), original);
            looper.play();
            for _ in 0..2 {
                let mut played = Vec::new();
                for position in 0..looper.length() {
                    while let Some(event) = looper.next_event() {
                        played.push((position, event));
                    }
                    looper.advance();
                }
                let expected: Vec<_> = original
                    .iter()
                    .map(|e| {
                        (
                            (e.position_beats * 60.0 / bpm * f64::from(rate)).round() as usize,
                            e.event,
                        )
                    })
                    .collect();
                assert_eq!(played, expected);
            }
            looper.stop();
        }
        looper.configure(
            LoopSettings {
                bpm: 137.3,
                beats: 2,
            },
            44100,
        );
        assert!(looper.events().is_empty());
    }

    #[test]
    fn rounded_boundary_events_are_played_in_order_on_the_last_sample() {
        let mut looper = Looper::new(
            LoopSettings {
                bpm: 300.0,
                beats: 1,
            },
            8,
        );
        looper.restore(&[
            RecordedEvent {
                position_beats: 0.99,
                event: LoopNoteEvent::On {
                    id: 60,
                    pitch: 60,
                    velocity: Default::default(),
                },
            },
            RecordedEvent {
                position_beats: 0.999,
                event: LoopNoteEvent::Off { id: 60 },
            },
        ]);
        looper.play();
        for _ in 0..looper.length() - 1 {
            assert!(looper.next_event().is_none());
            looper.advance();
        }
        assert!(matches!(
            looper.next_event(),
            Some(LoopNoteEvent::On { .. })
        ));
        assert!(matches!(
            looper.next_event(),
            Some(LoopNoteEvent::Off { .. })
        ));
        assert!(looper.next_event().is_none());
    }

    #[test]
    fn stopping_a_partial_take_records_releases_before_replaying_it() {
        let mut looper = Looper::new(
            LoopSettings {
                bpm: 120.0,
                beats: 1,
            },
            8,
        );
        looper.start_recording();
        looper.record_event(LoopNoteEvent::On {
            id: 60,
            pitch: 60,
            velocity: Default::default(),
        });
        looper.advance();
        looper.stop();
        looper.play();
        assert!(matches!(
            looper.next_event(),
            Some(LoopNoteEvent::On { id: 60, .. })
        ));
        looper.advance();
        assert!(matches!(
            looper.next_event(),
            Some(LoopNoteEvent::Off { id: 60 })
        ));
    }

    #[test]
    fn armed_recording_waits_for_the_boundary_and_stop_cancels_it() {
        let mut looper = Looper::new(
            LoopSettings {
                bpm: 120.0,
                beats: 1,
            },
            8,
        );
        looper.play();
        looper.advance();
        looper.arm_recording();
        looper.record_event(LoopNoteEvent::On {
            id: 60,
            pitch: 60,
            velocity: Default::default(),
        });
        assert!(looper.events.is_empty());
        for _ in 0..2 {
            looper.advance();
        }
        assert_eq!(looper.state(), LoopState::Playing);
        assert!(looper.armed());
        assert_eq!(looper.position(), 3);
        looper.advance();
        assert_eq!(looper.state(), LoopState::Recording);
        assert_eq!(looper.position(), 0);
        assert!(!looper.armed());
        for _ in 0..4 {
            looper.advance();
        }
        assert_eq!(looper.state(), LoopState::Playing);
        looper.arm_recording();
        looper.stop();
        looper.play();
        for _ in 0..4 {
            looper.advance();
        }
        assert_eq!(looper.state(), LoopState::Playing);
        assert!(!looper.armed());
    }

    #[test]
    fn recorded_notes_repeat_and_held_notes_get_a_release() {
        let settings = LoopSettings {
            bpm: 120.0,
            beats: 1,
        };
        let mut looper = Looper::new(settings, 8);

        looper.start_recording();
        looper.record_event(LoopNoteEvent::On {
            id: 60,
            pitch: 60,
            velocity: Default::default(),
        });

        for _ in 0..4 {
            looper.advance();
        }

        // Check two complete playback passes.
        for _ in 0..2 {
            assert!(matches!(
                looper.next_event(),
                Some(LoopNoteEvent::On {
                    id: 60,
                    pitch: 60,
                    ..
                })
            ));
            assert!(looper.next_event().is_none());

            for _ in 0..3 {
                looper.advance();
                if looper.position_samples < 3 {
                    assert!(looper.next_event().is_none());
                }
            }

            assert!(matches!(
                looper.next_event(),
                Some(LoopNoteEvent::Off { id: 60 })
            ));
            assert!(looper.next_event().is_none());

            looper.advance();
        }
    }

    #[test]
    fn recording_switches_to_playback_at_the_loop_boundary() {
        let settings = LoopSettings {
            bpm: 120.0,
            beats: 1,
        };
        let mut looper = Looper::new(settings, 8);

        // Half a second at 8 samples/sec gives a four-sample loop.
        assert_eq!(looper.length_samples, 4);

        looper.start_recording();
        for _ in 0..3 {
            looper.advance();
        }
        assert_eq!(looper.state, LoopState::Recording);
        assert_eq!(looper.position_samples, 3);

        looper.advance();
        assert_eq!(looper.state, LoopState::Playing);
        assert_eq!(looper.position_samples, 0);

        for _ in 0..4 {
            looper.advance();
        }
        assert_eq!(looper.state, LoopState::Playing);
        assert_eq!(looper.position_samples, 0);
    }
}
