//! Versioned, editable recordings. Disk I/O and preparation run on the UI thread.
use crate::instrument::Instrument;
use crate::{config, constants};
use crate::{instrument_set::InstrumentSet, instrument_type::TrackRole};
use crate::{
    live_engine::{LiveEngine, LoopMonitor},
    looper::{LoopNoteEvent, LoopSettings, RecordedEvent},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SongTrack {
    pub id: u8,
    #[serde(alias = "synth_id")]
    pub instrument_id: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<TrackRole>,
    /// Preserve simultaneous notes without changing the role's sound.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requires_polyphony: bool,
    /// Higher values give featured parts first choice of separate players.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub assignment_priority: u8,
    #[serde(default = "default_track_input")]
    pub input: Option<crate::input::InputId>,
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
    pub volume: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<crate::storage::audio::Stem>,
    pub events: Vec<RecordedEvent>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Song {
    pub version: u32,
    #[serde(default)]
    pub note_routes: Option<Vec<crate::input::NoteRoute>>,
    #[serde(default)]
    pub inputs: Option<Vec<crate::input::InputConfig>>,
    pub sample_rate: u32,
    pub settings: LoopSettings,
    #[serde(default)]
    pub time_signature: crate::tempo::TimeSignature,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tempo_changes: Vec<crate::tempo::TempoChange>,
    pub click_enabled: bool,
    #[serde(default)]
    pub click_solo: bool,
    pub selected_instrument: u8,
    pub instruments: Vec<Instrument>,
    pub tracks: Vec<SongTrack>,
}
fn is_zero(value: &u8) -> bool {
    *value == 0
}

fn default_track_input() -> Option<crate::input::InputId> {
    Some(crate::input::DEFAULT_INPUT_ID)
}
impl SongTrack {
    pub fn resolved_role(&self, kind: crate::presets::InstrumentKind) -> TrackRole {
        self.role.unwrap_or_else(|| TrackRole::for_instrument(kind))
    }

    pub fn validate(&self, loop_beats: u32) -> Result<(), String> {
        if let Some(stem) = &self.audio {
            if !self.events.is_empty() {
                return Err(format!(
                    "Track {} cannot combine a recording and notes",
                    self.id
                ));
            }
            stem.validate()?;
        }
        let length = f64::from(loop_beats);
        if self.events.len() > config::RECORDING_CAPACITY {
            return Err(format!(
                "Track {} exceeds the recording capacity of {} events",
                self.id,
                config::RECORDING_CAPACITY
            ));
        }
        if !self.volume.is_finite() || !(0.0..=1.0).contains(&self.volume) {
            return Err(format!("Track {} volume must be between 0 and 1", self.id));
        }
        let invalid_notes = || {
            format!(
                "Track {} has invalid, out-of-order, or unreleased notes (positions must be below {} beats, pitches 0–{})",
                self.id,
                loop_beats,
                constants::MIDI_MAX_PITCH,
            )
        };
        let mut held = [false; config::NOTE_ID_COUNT];
        let mut previous = 0.0;
        for e in &self.events {
            if !e.position_beats.is_finite()
                || e.position_beats < previous
                || e.position_beats >= length
            {
                return Err(invalid_notes());
            }
            previous = e.position_beats;
            match e.event {
                LoopNoteEvent::On { id, pitch, .. } => {
                    if pitch > constants::MIDI_MAX_PITCH || held[id as usize] {
                        return Err(invalid_notes());
                    }
                    held[id as usize] = true;
                }
                LoopNoteEvent::Off { id } => {
                    if !held[id as usize] {
                        return Err(invalid_notes());
                    }
                    held[id as usize] = false;
                }
            }
        }
        if held.iter().any(|h| *h) {
            return Err(invalid_notes());
        }
        Ok(())
    }
}

impl Song {
    pub fn has_recordings(&self) -> bool {
        self.tracks.iter().any(|t| t.audio.is_some())
    }

    /// Resolve solo before splitting the song across players.
    pub fn enabled_tracks(&self) -> impl Iterator<Item = &SongTrack> {
        let solo = self.click_solo || self.tracks.iter().any(|track| track.solo);
        self.tracks
            .iter()
            .filter(move |track| !track.muted && (!solo || track.solo))
    }

    /// Studio can edit empty tracks live. A band should only distribute sounding parts.
    pub fn playable_tracks(&self) -> impl Iterator<Item = &SongTrack> {
        self.enabled_tracks().filter(|track| {
            track.volume > 0.0 && (track.audio.is_some() || !track.events.is_empty())
        })
    }

    /// Keep all live keyboards. Omit track IDs for the full song or sounds for song presets.
    pub fn prepare_studio(
        &self,
        tracks: Option<&[u8]>,
        rate: u32,
        monitor: LoopMonitor,
        instruments: Option<InstrumentSet>,
    ) -> Result<Box<LiveEngine>, String> {
        if let Some(ids) = tracks {
            self.check_track_ids(ids)?;
        }
        LiveEngine::from_project_tracks(self, rate, Some(monitor), tracks, instruments)
    }

    /// Render only the assigned tracks without live keyboards or scopes.
    pub fn prepare_playback(
        &self,
        ids: &[u8],
        rate: u32,
        instruments: InstrumentSet,
    ) -> Result<Box<LiveEngine>, String> {
        if ids.is_empty() {
            return Err("Playback needs at least one assigned track".into());
        }
        self.check_track_ids(ids)?;
        LiveEngine::from_project_tracks(self, rate, None, Some(ids), Some(instruments))
    }

    fn check_track_ids(&self, ids: &[u8]) -> Result<(), String> {
        for id in ids {
            if !self.tracks.iter().any(|track| track.id == *id) {
                return Err(format!("Song has no track with id {id}"));
            }
        }
        Ok(())
    }

    /// Compact, validated song data for transfer between players.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        Self::check_size(bytes.len())?;
        Ok(bytes)
    }

    /// Network sessions accept the current song format. Legacy imports happen on disk.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        Self::check_size(bytes.len())?;
        let song: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        song.validate()?;
        Ok(song)
    }

    fn check_size(len: usize) -> Result<(), String> {
        if len as u64 > config::MAX_PROJECT_FILE_BYTES {
            return Err("Song exceeds the size limit".into());
        }
        Ok(())
    }

    pub fn track_instrument(&self, id: u8) -> Option<&Instrument> {
        let track = self.tracks.iter().find(|track| track.id == id)?;
        self.instrument(track.instrument_id)
    }

    pub fn instrument(&self, id: u8) -> Option<&Instrument> {
        self.instruments.iter().find(|slot| slot.id == id)
    }

    /// Label an assignment with the saved instrument names and mixer track numbers.
    pub fn track_labels(&self, ids: &[u8]) -> String {
        ids.iter()
            .map(|&id| match self.track_instrument(id) {
                Some(slot) => format!("{} (Track {id})", slot.label()),
                None => format!("Track {id}"),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn resolved_inputs(&self) -> Vec<crate::input::InputConfig> {
        if let Some(inputs) = &self.inputs {
            return inputs.clone();
        }
        let mut inputs = crate::input::default_inputs();
        // Early routing projects had two fixed keyboard inputs but no input definitions.
        if self
            .note_routes
            .as_ref()
            .is_some_and(|routes| routes.iter().any(|r| r.input.0 == 2))
            || self
                .tracks
                .iter()
                .any(|t| t.input.is_some_and(|id| id.0 == 2))
        {
            inputs.push(crate::input::InputConfig {
                id: crate::input::InputId(2),
                name: "Input 2".into(),
                kind: crate::input::InputKind::LowerKeys,
            });
        }
        inputs
    }
    pub fn resolved_note_routes(&self) -> Vec<crate::input::NoteRoute> {
        self.note_routes.clone().unwrap_or_else(|| {
            self.resolved_inputs()
                .first()
                .map(|input| {
                    vec![crate::input::NoteRoute {
                        input: input.id,
                        synth_id: self.selected_instrument,
                    }]
                })
                .unwrap_or_default()
        })
    }
    pub(crate) fn from_version_one(mut song: serde_json::Value) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct LegacySynth {
            id: u8,
            name: String,
            settings: crate::live_engine::SynthSettings,
        }
        let synths: Vec<LegacySynth> =
            serde_json::from_value(song["synths"].take()).map_err(|e| e.to_string())?;
        let mut instruments = Vec::with_capacity(synths.len());
        let presets = crate::presets::synth_presets();
        for synth in synths {
            synth.settings.validate()?;
            let preset = presets
                .iter()
                .find(|p| synth.name.eq_ignore_ascii_case(&p.name))
                .or_else(|| presets.iter().find(|p| p.settings == synth.settings))
                .or_else(|| {
                    presets.iter().find(|p| {
                        p.settings.oscillators.first_waveform()
                            == synth.settings.oscillators.first_waveform()
                    })
                })
                .ok_or_else(|| format!("Choose an instrument for legacy synth {}", synth.name))?;
            instruments.push(Instrument {
                id: synth.id,
                name: synth.name,
                kind: preset.instrument,
                drum_map: Vec::new(),
            });
        }
        song["instruments"] = serde_json::to_value(instruments).map_err(|e| e.to_string())?;
        song["selected_instrument"] = song["selected_synth"].take();
        song["version"] = config::PROJECT_FORMAT_VERSION.into();
        serde_json::from_value(song).map_err(|e| e.to_string())
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.version != config::PROJECT_FORMAT_VERSION {
            return Err(format!(
                "Unsupported project version {} (expected {})",
                self.version,
                config::PROJECT_FORMAT_VERSION
            ));
        }
        if !(1..=config::MAX_PROJECT_SAMPLE_RATE).contains(&self.sample_rate) {
            return Err(format!(
                "Sample rate must be 1–{} Hz",
                config::MAX_PROJECT_SAMPLE_RATE
            ));
        }
        self.settings.validate().map_err(|e| e.to_string())?;
        self.time_signature.validate()?;
        crate::tempo::TempoMap::validate(&self.tempo_changes, self.settings)?;
        if self.instruments.is_empty() {
            return Err("A project needs at least one instrument".into());
        }
        let mut ids = [false; config::NOTE_ID_COUNT];
        for instrument in &self.instruments {
            if instrument.id == 0 || std::mem::replace(&mut ids[usize::from(instrument.id)], true) {
                return Err(format!(
                    "Instrument {} has a zero or duplicate ID (allowed IDs: 1–255)",
                    instrument.id
                ));
            }
            instrument
                .validate_drum_map()
                .map_err(|error| format!("Instrument {}: {error}", instrument.id))?;
            if instrument.name.len() > config::MAX_SYNTH_NAME_BYTES {
                return Err(format!(
                    "Instrument {} name exceeds {} bytes",
                    instrument.id,
                    config::MAX_SYNTH_NAME_BYTES
                ));
            }
        }
        if !ids[usize::from(self.selected_instrument)] {
            return Err(format!(
                "Selected instrument {} does not exist",
                self.selected_instrument
            ));
        }
        let inputs = self.resolved_inputs();
        if inputs.len() > config::MAX_INPUTS {
            return Err(crate::input::RoutingError::InputLimit.message());
        }
        let mut input_ids = [false; config::MAX_INPUTS];
        for input in &inputs {
            let index = input
                .id
                .index()
                .ok_or_else(|| crate::input::RoutingError::InputLimit.message())?;
            if std::mem::replace(&mut input_ids[index], true) {
                return Err("Duplicate input ID".into());
            }
            if input.name.len() > config::MAX_SYNTH_NAME_BYTES {
                return Err("Input name is too long".into());
            }
        }
        let mut seen = [[false; config::NOTE_ID_COUNT]; config::MAX_INPUTS];
        for route in self.resolved_note_routes() {
            let index = route
                .input
                .index()
                .filter(|index| input_ids[*index])
                .ok_or("Unknown note input in routing")?;
            if !ids[usize::from(route.synth_id)]
                || std::mem::replace(&mut seen[index][usize::from(route.synth_id)], true)
            {
                return Err("Missing instrument or duplicate note route".into());
            }
            if seen[index].iter().filter(|enabled| **enabled).count() > config::MAX_SYNTHS_PER_INPUT
            {
                return Err(crate::input::RoutingError::ConnectionLimit.message());
            }
        }
        let mut tracks = [false; config::NOTE_ID_COUNT];
        for track in &self.tracks {
            if track
                .input
                .is_some_and(|input| input.index().is_none_or(|index| !input_ids[index]))
            {
                return Err(format!("Track {} has an unknown note input", track.id));
            }
            if track.id == 0 || std::mem::replace(&mut tracks[usize::from(track.id)], true) {
                return Err(format!(
                    "Track {} has a zero or duplicate ID (allowed IDs: 1–255)",
                    track.id
                ));
            }
            let Some(instrument) = self.instrument(track.instrument_id) else {
                return Err(format!(
                    "Track {} refers to missing instrument {}",
                    track.id, track.instrument_id
                ));
            };
            if (track.resolved_role(instrument.kind) == TrackRole::Percussion)
                != (TrackRole::for_instrument(instrument.kind) == TrackRole::Percussion)
            {
                return Err(format!(
                    "Track {} must use a percussion role with a drum instrument, and a pitched role with a pitched instrument",
                    track.id
                ));
            }
            track.validate(self.settings.beats)?;
            if !instrument.drum_map.is_empty() {
                for event in &track.events {
                    if let LoopNoteEvent::On { pitch, .. } = event.event
                        && !instrument
                            .drum_map
                            .iter()
                            .any(|range| (range.first..=range.last).contains(&pitch))
                    {
                        return Err(format!(
                            "Track {} has unmapped MIDI note {pitch} at beat {} in drum kit {}",
                            track.id,
                            event.position_beats,
                            instrument.label()
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{presets::InstrumentKind, synth_event::SynthEvent};
    fn example() -> Song {
        Song {
            version: config::PROJECT_FORMAT_VERSION,
            note_routes: None,
            inputs: None,
            sample_rate: 8000,
            time_signature: Default::default(),
            tempo_changes: vec![],
            settings: LoopSettings {
                bpm: 300.0,
                beats: 1,
            },
            click_enabled: false,
            click_solo: false,
            selected_instrument: 7,
            instruments: vec![Instrument {
                id: 7,
                name: "Bass".into(),
                kind: InstrumentKind::Bass,
                drum_map: Vec::new(),
            }],
            tracks: vec![SongTrack {
                audio: None,
                id: 9,
                instrument_id: 7,
                role: None,
                requires_polyphony: false,
                assignment_priority: 0,
                input: Some(crate::input::DEFAULT_INPUT_ID),
                muted: false,
                solo: false,
                volume: 0.5,
                events: vec![
                    RecordedEvent {
                        position_beats: 0.0,
                        event: LoopNoteEvent::On {
                            id: 60,
                            pitch: 60,
                            velocity: Default::default(),
                        },
                    },
                    RecordedEvent {
                        position_beats: 0.5,
                        event: LoopNoteEvent::Off { id: 60 },
                    },
                ],
            }],
        }
    }
    #[test]
    fn studio_allows_empty_selection_and_both_modes_reject_unknown_tracks() {
        let song = example();
        let studio = song
            .prepare_studio(Some(&[]), 8000, LoopMonitor::default(), None)
            .unwrap();
        assert_eq!(studio.playback_beat(), 0.0);
        let studio_error = song
            .prepare_studio(Some(&[42]), 8000, LoopMonitor::default(), None)
            .err()
            .unwrap();
        let playback_error = song
            .prepare_playback(&[42], 8000, InstrumentSet::default())
            .err()
            .unwrap();
        assert_eq!(studio_error, "Song has no track with id 42");
        assert_eq!(playback_error, studio_error);
    }

    #[test]
    fn assignments_exclude_silent_tracks_and_respect_song_wide_solo() {
        use crate::assignment::AssignmentTrack;
        let mut song = example();
        for id in 1..=4 {
            let mut track = song.tracks[0].clone();
            track.id = id;
            match id {
                1 => track.muted = true,
                2 => track.events.clear(),
                3 => track.volume = 0.0,
                _ => {}
            }
            song.tracks.push(track);
        }
        let ids = |song: &Song| {
            AssignmentTrack::from_song(song)
                .unwrap()
                .into_iter()
                .map(|track| track.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&song), [9, 4]);
        song.tracks[0].solo = true;
        assert_eq!(ids(&song), [9]);
        let render = |id| {
            let mut player = song
                .prepare_playback(&[id], 8000, InstrumentSet::default())
                .unwrap();
            player.start_at_beat(0.0);
            (0..800).any(|_| player.next_sample() != 0.0)
        };
        assert!(render(9));
        assert!(!render(4));
        song.tracks[0].muted = true;
        assert!(ids(&song).is_empty());
    }

    #[test]
    fn song_bytes_preserve_the_wire_format_and_reject_invalid_data() {
        let mut song = example();
        let bytes = song.to_bytes().unwrap();
        assert_eq!(bytes, serde_json::to_vec(&song).unwrap());
        assert!(Song::from_bytes(&bytes).unwrap() == song);
        assert!(Song::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        song.sample_rate = 0;
        assert!(song.to_bytes().is_err());
        assert!(Song::from_bytes(&serde_json::to_vec(&song).unwrap()).is_err());
        assert!(Song::check_size(config::MAX_PROJECT_FILE_BYTES as usize + 1).is_err());
    }

    #[test]
    fn velocity_defaults_to_full_and_round_trips_only_when_needed() {
        let original = example();
        let mut json = serde_json::to_value(&original).unwrap();
        let on = &mut json["tracks"][0]["events"][0]["event"]["On"];
        assert!(on.get("velocity").is_none());
        assert!(serde_json::from_value::<Song>(json.clone()).unwrap() == original);
        for value in [0, 128, 255] {
            json["tracks"][0]["events"][0]["event"]["On"]["velocity"] = value.into();
            assert!(serde_json::from_value::<Song>(json.clone()).is_err());
        }
        json["tracks"][0]["events"][0]["event"]["On"]["velocity"] = 64.into();
        let restored = serde_json::from_value::<Song>(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(restored).unwrap(), json);
    }

    #[test]
    fn velocity_scales_pitched_and_drum_notes_including_mid_note_starts() {
        let mut song = example();
        let render = |song: &Song, beat| {
            let mut engine = song
                .prepare_studio(None, 44100, LoopMonitor::default(), None)
                .unwrap();
            engine.start_at_beat(beat);
            (0..1500).map(|_| engine.next_sample()).collect::<Vec<_>>()
        };
        for drums in [false, true] {
            if drums {
                song.instruments[0] = Instrument::drum_kit(
                    7,
                    "Kit".into(),
                    vec![crate::instrument::DrumRange {
                        first: 60,
                        last: 60,
                        kind: InstrumentKind::Kick,
                        play_pitch: Some(69),
                        gain: 0.6,
                    }],
                )
                .unwrap();
            }
            for beat in [0., 0.25] {
                let mut soft = song.clone();
                let LoopNoteEvent::On { velocity, .. } = &mut soft.tracks[0].events[0].event else {
                    unreachable!()
                };
                *velocity = crate::looper::Velocity::new(64).unwrap();
                let loud = render(&song, beat);
                let quiet = render(&soft, beat);
                assert!(loud.iter().any(|x| x.abs() > 0.001));
                assert!(
                    loud.iter()
                        .zip(quiet)
                        .all(|(a, b)| (a * 64. / 127. - b).abs() < 0.00001)
                );
            }
        }
    }

    #[test]
    fn assignment_labels_distinguish_tracks_with_the_same_instrument() {
        let mut song = example();
        let mut second = example().tracks.pop().unwrap();
        second.id = 3;
        song.tracks.push(second);
        assert_eq!(song.track_labels(&[3, 9]), "Bass (Track 3), Bass (Track 9)");
        song.instruments[0].name.clear();
        assert_eq!(song.track_labels(&[9]), "Bass (Track 9)");
    }

    #[test]
    fn loading_a_legacy_song_does_not_import_its_output_devices() {
        let mut json = serde_json::to_value(example()).unwrap();
        json["mixer"] = serde_json::json!({"buses": [{"device": "old speakers"}]});
        let song: Song = serde_json::from_value(json).unwrap();
        song.validate().unwrap();
        assert!(serde_json::to_value(song).unwrap().get("mixer").is_none());
    }

    #[test]
    fn click_mute_and_solo_round_trip_and_restore() {
        let mut project = example();
        project.click_enabled = false;
        project.click_solo = true;
        let json = serde_json::to_value(&project).unwrap();
        let restored: Song = serde_json::from_value(json.clone()).unwrap();
        let monitor = LoopMonitor::default();
        let mut engine = restored
            .prepare_studio(None, 8000, monitor.clone(), None)
            .unwrap();
        engine.publish_status();
        assert!(!monitor.read().click_enabled);
        assert!(monitor.read().click_solo);
        let mut legacy = json;
        legacy.as_object_mut().unwrap().remove("click_solo");
        assert!(!serde_json::from_value::<Song>(legacy).unwrap().click_solo);
    }

    #[test]
    fn rejects_unmapped_kit_notes_but_accepts_notes_in_a_range() {
        let mut song = example();
        song.instruments[0] = Instrument::drum_kit(
            7,
            "Test kit".into(),
            vec![crate::instrument::DrumRange {
                first: 58,
                last: 60,
                kind: InstrumentKind::NoiseTom,
                play_pitch: None,
                gain: 1.0,
            }],
        )
        .unwrap();
        song.validate().unwrap();
        song.tracks[0].events[0].event = LoopNoteEvent::On {
            id: 60,
            pitch: 61,
            velocity: Default::default(),
        };
        let error = song.validate().unwrap_err();
        assert!(
            error.contains("Track 9")
                && error.contains("MIDI note 61")
                && error.contains("Test kit")
        );
    }

    #[test]
    fn saved_song_loads_and_prepares_with_the_current_format() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../data/songs/dammit.json");
        let project = crate::storage::songs::read(path).unwrap();
        assert_eq!(project.version, config::PROJECT_FORMAT_VERSION);
        assert_eq!(project.tracks.len(), 8);
        assert_eq!(project.instruments.len(), 8);
        let mut engine = project
            .prepare_studio(None, 48_000, LoopMonitor::default(), None)
            .unwrap();
        engine.handle(SynthEvent::PlayLoop(project.settings));
        assert!((0..48_000).any(|_| engine.next_sample().abs() > 0.001));
    }

    #[test]
    fn explicit_arrangement_role_round_trips_and_matches_instrument_category() {
        let mut song = example();
        let kind = song.instruments[0].kind;
        assert_eq!(
            song.tracks[0].resolved_role(kind),
            TrackRole::for_instrument(kind)
        );
        song.tracks[0].role = Some(TrackRole::Lead);
        song.tracks[0].assignment_priority = 3;
        let json = serde_json::to_vec(&song).unwrap();
        let restored: Song = serde_json::from_slice(&json).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored.tracks[0].resolved_role(kind), TrackRole::Lead);
        assert_eq!(restored.tracks[0].assignment_priority, 3);

        song.tracks[0].role = Some(TrackRole::Percussion);
        assert!(song.validate().unwrap_err().contains("drum instrument"));
    }

    #[test]
    fn demo_songs_load_and_render_a_full_loop() {
        for name in [
            "hey_jude",
            "kashmir",
            "dammit",
            "night_drive",
            "paper_lanterns",
            "clockwork_march",
            "ode_to_joy",
            "frere_jacques",
            "dreidel",
            "fur_elise",
            "bwv_847",
        ] {
            let path = format!("{}/../data/songs/{name}.json", env!("CARGO_MANIFEST_DIR"));
            let song = crate::storage::songs::read(&path)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let rate = 44_100;
            let mut engine = song
                .prepare_studio(None, rate, LoopMonitor::default(), None)
                .unwrap();
            engine.handle(SynthEvent::PlayLoop(song.settings));
            let mut peak = 0.0_f32;
            for _ in 0..crate::tempo::TempoMap::new(&song.tempo_changes)
                .length_samples(song.settings, rate)
            {
                let sample = engine.next_sample();
                assert!(sample.is_finite(), "{name} produced a non-finite sample");
                peak = peak.max(sample.abs());
            }
            assert!(peak > 0.001, "{name} rendered silence");
        }
    }

    #[test]
    fn the_same_assignment_renders_with_the_players_instrument_set() {
        let project = example();
        let render = |set| {
            let mut engine = project.prepare_playback(&[9], 8000, set).unwrap();
            engine.handle(SynthEvent::PlayLoop(project.settings));
            (0..1600).map(|_| engine.next_sample()).collect::<Vec<_>>()
        };
        let standard = render(InstrumentSet::default());
        let mellow = render(
            crate::storage::characters::get("Thrush")
                .unwrap()
                .instruments,
        );
        assert!(standard.iter().any(|sample| sample.abs() > 0.01));
        assert!(mellow.iter().any(|sample| sample.abs() > 0.01));
        assert_ne!(standard, mellow);
    }

    #[test]
    fn vocal_roles_round_trip_without_embedded_sound_settings() {
        for kind in [
            InstrumentKind::LeadVoice,
            InstrumentKind::HarmonyVoice,
            InstrumentKind::OohVoice,
        ] {
            let mut project = example();
            project.instruments[0].kind = kind;
            let mut json = serde_json::to_value(&project).unwrap();
            assert!(json["instruments"][0].get("settings").is_none());
            assert_eq!(json["tracks"][0]["instrument_id"], 7);
            let song: Song = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(song.instruments[0].kind, kind);
            json["instruments"][0]["kind"] = "unknown".into();
            assert!(serde_json::from_value::<Song>(json).is_err());
        }
    }

    #[test]
    fn configurable_inputs_round_trip_with_duplicate_types_and_enforce_caps() {
        let mut project = example();
        project.inputs = Some(vec![
            crate::input::InputConfig {
                id: crate::input::InputId(1),
                name: "First keys".into(),
                kind: crate::input::InputKind::UpperKeys,
            },
            crate::input::InputConfig {
                id: crate::input::InputId(2),
                name: "Second keys".into(),
                kind: crate::input::InputKind::UpperKeys,
            },
        ]);
        project.note_routes = Some(vec![crate::input::NoteRoute {
            input: crate::input::InputId(2),
            synth_id: 7,
        }]);
        project.tracks[0].input = Some(crate::input::InputId(2));
        project.validate().unwrap();
        let restored: Song =
            serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap();
        assert_eq!(restored.resolved_inputs(), project.resolved_inputs());
        assert_eq!(
            restored.resolved_note_routes(),
            project.resolved_note_routes()
        );
        let template = project.inputs.as_ref().unwrap()[0].clone();
        project.inputs = Some(
            (1..=config::MAX_INPUTS as u8 + 1)
                .map(|id| crate::input::InputConfig {
                    id: crate::input::InputId(id),
                    ..template.clone()
                })
                .collect(),
        );
        assert!(project.validate().unwrap_err().contains("Input limit"));
        let mut project = example();
        project.inputs = Some(crate::input::default_inputs());
        let kind = project.instruments[0].kind;
        for id in 8..=7 + config::MAX_SYNTHS_PER_INPUT as u8 {
            project.instruments.push(Instrument {
                id,
                name: format!("Synth {id}"),
                kind,
                drum_map: Vec::new(),
            });
        }
        project.note_routes = Some(
            (7..=7 + config::MAX_SYNTHS_PER_INPUT as u8)
                .map(|synth_id| crate::input::NoteRoute {
                    input: crate::input::InputId(1),
                    synth_id,
                })
                .collect(),
        );
        assert!(project.validate().unwrap_err().contains("at most"));
    }

    #[test]
    fn note_routes_and_track_inputs_round_trip_and_legacy_assignments_load_safely() {
        let mut project = example();
        project.note_routes = Some(vec![crate::input::NoteRoute {
            input: crate::input::SECOND_INPUT_ID,
            synth_id: 7,
        }]);
        project.tracks[0].input = Some(crate::input::SECOND_INPUT_ID);
        project.validate().unwrap();
        let mut json = serde_json::to_value(&project).unwrap();
        let restored: Song = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored.note_routes, project.note_routes);
        assert_eq!(
            restored.tracks[0].input,
            Some(crate::input::SECOND_INPUT_ID)
        );
        let mut engine = restored
            .prepare_studio(None, 8000, LoopMonitor::default(), None)
            .unwrap();
        engine.handle(SynthEvent::On {
            input: crate::input::DEFAULT_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        assert!((0..100).all(|_| engine.next_sample() == 0.0));
        engine.handle(SynthEvent::On {
            input: crate::input::SECOND_INPUT_ID,
            id: 60,
            pitch: 60,
        });
        assert!((0..100).any(|_| engine.next_sample() != 0.0));
        json.as_object_mut().unwrap().remove("note_routes");
        json["tracks"][0].as_object_mut().unwrap().remove("input");
        let legacy: Song = serde_json::from_value(json).unwrap();
        legacy.validate().unwrap();
        assert_eq!(legacy.tracks[0].input, Some(crate::input::DEFAULT_INPUT_ID));
        assert!(legacy.note_routes.is_none());
        project.note_routes.as_mut().unwrap()[0].input = crate::input::InputId(77);
        assert!(
            project
                .validate()
                .unwrap_err()
                .contains("Unknown note input")
        );
    }

    #[test]
    fn prepared_song_uses_separately_configured_routes() {
        let project = example();
        let mut config = crate::mixer::MixerConfig::default();
        config.buses[0].outputs = [Some(4), Some(5)];
        config.add_input(crate::mixer::Source::Track(9));
        config.inputs[0].sends[0].pan = -1.0;
        assert!(config.validate(2).is_err());
        let mut engine = project
            .prepare_studio(None, 8000, LoopMonitor::default(), None)
            .unwrap();
        engine.configure_outputs(6, config).unwrap();
        engine.handle(SynthEvent::PlayLoop(project.settings));
        let mut audible = false;
        for _ in 0..100 {
            let mut frame = [0.0; 6];
            engine.next_frame(&mut frame);
            assert_eq!([frame[0], frame[1], frame[2], frame[4], frame[5]], [0.0; 5]);
            audible |= frame[3] != 0.0;
        }
        assert!(audible);
    }

    #[test]
    fn exceeded_limits_name_the_setting_and_allowed_range() {
        let mut project = example();
        project.settings.bpm = config::MAX_BPM + 1.0;
        assert!(project.validate().unwrap_err().contains("BPM must be"));
        project.settings.bpm = 120.0;
        project.settings.beats = config::MAX_LOOP_BEATS + 1;
        assert!(
            project
                .validate()
                .unwrap_err()
                .contains("Loop length must be")
        );
        project.settings.beats = 8;
        let event = project.tracks[0].events[0];
        project.tracks[0]
            .events
            .resize(config::RECORDING_CAPACITY + 1, event);
        assert!(
            project
                .validate()
                .unwrap_err()
                .contains("recording capacity")
        );
    }

    #[test]
    fn byte_id_maximum_is_supported_and_larger_ids_are_rejected() {
        let mut project = example();
        project.instruments[0].id = 255;
        project.selected_instrument = 255;
        project.tracks[0].id = 255;
        project.tracks[0].instrument_id = 255;
        project.validate().unwrap();
        let mut json = serde_json::to_value(&project).unwrap();
        json["instruments"][0]["id"] = serde_json::json!(256);
        assert!(serde_json::from_value::<Song>(json).is_err());
    }

    #[test]
    fn solo_is_saved_and_older_projects_default_to_unsoloed() {
        let mut p = example();
        p.tracks[0].solo = true;
        let mut json = serde_json::to_value(&p).unwrap();
        assert!(serde_json::from_value::<Song>(json.clone()).unwrap().tracks[0].solo);
        json["tracks"][0].as_object_mut().unwrap().remove("solo");
        assert!(!serde_json::from_value::<Song>(json).unwrap().tracks[0].solo);
    }

    #[test]
    fn json_round_trip_restores_audio_routing_and_rescales_timing() {
        let original = example();
        let json = serde_json::to_string_pretty(&original).unwrap();
        let restored: Song = serde_json::from_str(&json).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored.instruments[0].name, "Bass");
        for rate in [8000, 16000] {
            let mut engine = restored
                .prepare_studio(None, rate, LoopMonitor::default(), None)
                .unwrap();
            engine.handle(SynthEvent::PlayLoop(restored.settings));
            let audio: Vec<_> = (0..rate / 5).map(|_| engine.next_sample()).collect();
            assert!(audio[..(rate / 10) as usize].iter().any(|v| v.abs() > 0.01));
            let sound = original.instruments[0].kind.preset().settings;
            let mut reference = crate::synth::Synth::new(8, sound.oscillators, sound.mode);
            reference.set_envelope(sound.env);
            let freq = 440.0 * 2.0_f64.powf((60.0 - 69.0) / 12.0);
            reference.note_on(60, freq, sound.amplitude, 0.25, rate);
            for (index, sample) in audio.iter().enumerate() {
                if index == (rate / 10) as usize {
                    reference.note_off(60, 0.25, rate);
                }
                assert_eq!(*sample, (reference.next_sample(rate) * 0.5) as f32);
            }
        }
    }
    #[test]
    fn invalid_projects_are_rejected_before_preparation() {
        let mut p = example();
        p.version = config::PROJECT_FORMAT_VERSION + 1;
        assert!(p.validate().is_err());
        p.version = config::PROJECT_FORMAT_VERSION;
        p.tracks[0].instrument_id = 100;
        assert!(p.validate().is_err());
        p.tracks[0].instrument_id = 7;
        p.tracks[0].events[1].position_beats = 1.0;
        assert!(p.validate().is_err());
        p.tracks[0].events[1].position_beats = 0.5;
        p.tracks[0].events.pop();
        assert!(p.validate().is_err());
        assert!(serde_json::from_str::<Song>("not json").is_err());
    }
    #[test]
    fn disk_save_is_reloadable_and_can_replace_an_existing_project() {
        let path = std::env::temp_dir().join(format!(
            "{}-project-test-{}.json",
            crate::config::APP_NAME.slug,
            std::process::id()
        ));
        let path = path.to_str().unwrap();
        let mut p = example();
        crate::storage::songs::write(path, &p).unwrap();
        p.instruments[0].name = "Edited".into();
        crate::storage::songs::write(path, &p).unwrap();
        assert_eq!(
            crate::storage::songs::read(path).unwrap().instruments[0].name,
            "Edited"
        );
        assert_eq!(
            crate::storage::songs::read(&format!("{path}.bak"))
                .unwrap()
                .instruments[0]
                .name,
            "Bass"
        );
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(format!("{path}.bak")).unwrap();
    }
}
