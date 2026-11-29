//! Versioned, editable recordings. Disk I/O and preparation run on the UI thread.
use crate::{config, constants};
use crate::{
    live_engine::{LiveEngine, LoopMonitor, SynthSettings},
    looper::{LoopNoteEvent, LoopSettings, RecordedEvent},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct ProjectSynth {
    pub id: u8,
    pub name: String,
    pub settings: SynthSettings,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct ProjectTrack {
    pub id: u8,
    pub synth_id: u8,
    #[serde(default = "default_track_input")]
    pub input: Option<crate::input::InputId>,
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
    pub volume: f32,
    pub events: Vec<RecordedEvent>,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Project {
    pub version: u32,
    #[serde(default)]
    pub mixer: Option<crate::mixer::MixerConfig>,
    #[serde(default)]
    pub note_routes: Option<Vec<crate::input::NoteRoute>>,
    #[serde(default)]
    pub inputs: Option<Vec<crate::input::InputConfig>>,
    pub sample_rate: u32,
    pub settings: LoopSettings,
    pub click_enabled: bool,
    #[serde(default)]
    pub click_solo: bool,
    pub selected_synth: u8,
    pub synths: Vec<ProjectSynth>,
    pub tracks: Vec<ProjectTrack>,
}
fn default_track_input() -> Option<crate::input::InputId> {
    Some(crate::input::DEFAULT_INPUT_ID)
}
impl Project {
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
                        synth_id: self.selected_synth,
                    }]
                })
                .unwrap_or_default()
        })
    }
    pub fn read(path: &str) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        // Bound untrusted input before allocating/deserializing it.
        if file.metadata().map_err(|e| e.to_string())?.len() > config::MAX_PROJECT_FILE_BYTES {
            return Err(format!(
                "Project exceeds {} bytes",
                config::MAX_PROJECT_FILE_BYTES
            ));
        }
        let project: Self = serde_json::from_reader(file).map_err(|e| e.to_string())?;
        project.validate()?;
        Ok(project)
    }
    pub fn write(&self, path: &str) -> Result<(), String> {
        self.validate()?;
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if let Some(parent) = std::path::Path::new(path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        // Write beside the destination, then replace it only after a complete write.
        let temporary = format!("{path}.tmp");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|e| e.to_string())?;
        use std::io::Write;
        let result = (|| {
            file.write_all(&data)?;
            file.sync_all()?;
            if std::path::Path::new(path).exists() {
                std::fs::copy(path, format!("{path}.bak"))?;
            }
            std::fs::rename(&temporary, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result.map_err(|e| e.to_string())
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
        if !self.settings.bpm.is_finite()
            || !(config::MIN_BPM..=config::MAX_BPM).contains(&self.settings.bpm)
        {
            return Err(format!(
                "BPM must be {}–{}",
                config::MIN_BPM,
                config::MAX_BPM
            ));
        }
        if !(config::MIN_LOOP_BEATS..=config::MAX_LOOP_BEATS).contains(&self.settings.beats) {
            return Err(format!(
                "Loop length must be {}–{} beats",
                config::MIN_LOOP_BEATS,
                config::MAX_LOOP_BEATS
            ));
        }
        if self.synths.is_empty() {
            return Err("A project needs at least one synth".into());
        }
        if let Some(mixer) = &self.mixer {
            mixer.validate(config::MAX_OUTPUT_CHANNELS)?;
        }
        let mut ids = [false; config::NOTE_ID_COUNT];
        for synth in &self.synths {
            let s = synth.settings;
            if !s.amplitude.is_finite()
                || !(0.0..=config::MAX_SYNTH_AMPLITUDE).contains(&s.amplitude)
            {
                return Err(format!(
                    "Synth {} amplitude must be 0–{}",
                    synth.id,
                    config::MAX_SYNTH_AMPLITUDE
                ));
            }
            if synth.id == 0 || std::mem::replace(&mut ids[usize::from(synth.id)], true) {
                return Err(format!(
                    "Synth {} has a zero or duplicate ID (allowed IDs: 1–255)",
                    synth.id
                ));
            }
            if synth.name.len() > config::MAX_SYNTH_NAME_BYTES {
                return Err(format!(
                    "Synth {} name exceeds {} bytes",
                    synth.id,
                    config::MAX_SYNTH_NAME_BYTES
                ));
            }
            if !(config::MIN_OCTAVE_SHIFT..=config::MAX_OCTAVE_SHIFT).contains(&s.octave_shift) {
                return Err(format!(
                    "Synth {} octave shift must be {}–{}",
                    synth.id,
                    config::MIN_OCTAVE_SHIFT,
                    config::MAX_OCTAVE_SHIFT
                ));
            }
            for (name, v, max) in [
                ("attack", s.env.attack_sec(), config::MAX_ATTACK_SEC),
                ("decay", s.env.decay_sec(), config::MAX_DECAY_SEC),
                ("sustain", s.env.sustain_level(), 1.0),
                ("release", s.env.release_sec(), config::MAX_RELEASE_SEC),
            ] {
                if !v.is_finite() || !(0.0..=max).contains(&v) {
                    return Err(format!(
                        "Synth {} envelope {name} must be finite and between 0 and {max}",
                        synth.id
                    ));
                }
            }
        }
        if !ids[usize::from(self.selected_synth)] {
            return Err(format!(
                "Selected synth {} does not exist",
                self.selected_synth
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
                return Err("Missing synth or duplicate note route".into());
            }
            if seen[index].iter().filter(|enabled| **enabled).count() > config::MAX_SYNTHS_PER_INPUT
            {
                return Err(crate::input::RoutingError::ConnectionLimit.message());
            }
        }
        let length = f64::from(self.settings.beats);
        let mut tracks = [false; config::NOTE_ID_COUNT];
        for track in &self.tracks {
            if track
                .input
                .is_some_and(|input| input.index().is_none_or(|index| !input_ids[index]))
            {
                return Err(format!("Track {} has an unknown note input", track.id));
            }
            if track.events.len() > config::RECORDING_CAPACITY {
                return Err(format!(
                    "Track {} exceeds the recording capacity of {} events",
                    track.id,
                    config::RECORDING_CAPACITY
                ));
            }
            if track.id == 0 || std::mem::replace(&mut tracks[usize::from(track.id)], true) {
                return Err(format!(
                    "Track {} has a zero or duplicate ID (allowed IDs: 1–255)",
                    track.id
                ));
            }
            if !ids[usize::from(track.synth_id)] {
                return Err(format!(
                    "Track {} refers to missing synth {}",
                    track.id, track.synth_id
                ));
            }
            if !track.volume.is_finite() || !(0.0..=1.0).contains(&track.volume) {
                return Err(format!("Track {} volume must be between 0 and 1", track.id));
            }
            let invalid_notes = || {
                format!(
                    "Track {} has invalid, out-of-order, or unreleased notes (positions must be below {} beats, pitches 0–{})",
                    track.id,
                    self.settings.beats,
                    constants::MIDI_MAX_PITCH,
                )
            };
            let mut held = [false; config::NOTE_ID_COUNT];
            let mut previous = 0.0;
            for e in &track.events {
                if !e.position_beats.is_finite()
                    || e.position_beats < previous
                    || e.position_beats >= length
                {
                    return Err(invalid_notes());
                }
                previous = e.position_beats;
                match e.event {
                    LoopNoteEvent::On { id, pitch } => {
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
        }
        Ok(())
    }
    pub fn prepare(&self, rate: u32, monitor: LoopMonitor) -> Box<LiveEngine> {
        LiveEngine::from_project(self, rate, monitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{envelope::Adsr, synth::VoiceMode, synth_event::SynthEvent, waveform::Waveform};
    fn example() -> Project {
        Project {
            version: config::PROJECT_FORMAT_VERSION,
            mixer: None,
            note_routes: None,
            inputs: None,
            sample_rate: 8000,
            settings: LoopSettings {
                bpm: 300.0,
                beats: 1,
            },
            click_enabled: false,
            click_solo: false,
            selected_synth: 7,
            synths: vec![ProjectSynth {
                id: 7,
                name: "Bass".into(),
                settings: SynthSettings {
                    amplitude: crate::config::LIVE_NOTE_AMPLITUDE,
                    waveform: Waveform::Sine,
                    mode: VoiceMode::Polyphonic,
                    env: Adsr::new(0.0, 0.0, 1.0, 0.005),
                    octave_shift: -2,
                },
            }],
            tracks: vec![ProjectTrack {
                id: 9,
                synth_id: 7,
                input: Some(crate::input::DEFAULT_INPUT_ID),
                muted: false,
                solo: false,
                volume: 0.5,
                events: vec![
                    RecordedEvent {
                        position_beats: 0.0,
                        event: LoopNoteEvent::On { id: 60, pitch: 60 },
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
    fn delays_round_trip_and_legacy_projects_default_to_zero() {
        let mut project = example();
        let mut mixer = crate::mixer::MixerConfig::default();
        mixer.buses[0].delay_ms = 130.0;
        mixer.buses[0].solo = true;
        mixer.output_delays.push(crate::mixer::OutputDelay {
            device: "laptop".into(),
            delay_ms: 25.0,
        });
        project.mixer = Some(mixer.clone());
        let mut json = serde_json::to_value(&project).unwrap();
        let restored: Project = serde_json::from_value(json.clone()).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored.mixer, Some(mixer));
        json["mixer"]
            .as_object_mut()
            .unwrap()
            .remove("output_delays");
        json["mixer"]["buses"][0]
            .as_object_mut()
            .unwrap()
            .remove("delay_ms");
        json["mixer"]["buses"][0]
            .as_object_mut()
            .unwrap()
            .remove("solo");
        let restored: Project = serde_json::from_value(json).unwrap();
        let mixer = restored.mixer.unwrap();
        assert!(!mixer.buses[0].solo);
        assert_eq!(mixer.buses[0].delay_ms, 0.0);
        assert!(mixer.output_delays.is_empty());
    }

    #[test]
    fn bus_devices_round_trip_and_older_projects_follow_the_default() {
        let mut project = example();
        let mut mixer = crate::mixer::MixerConfig::default();
        mixer.buses[0].device = Some("speaker-device-id".into());
        project.mixer = Some(mixer);
        let json = serde_json::to_value(&project).unwrap();
        let restored: Project = serde_json::from_value(json.clone()).unwrap();
        restored.validate().unwrap();
        assert_eq!(
            restored.mixer.unwrap().buses[0].device.as_deref(),
            Some("speaker-device-id")
        );
        let mut legacy = json;
        legacy["mixer"]["buses"][0]
            .as_object_mut()
            .unwrap()
            .remove("device");
        assert_eq!(
            serde_json::from_value::<Project>(legacy)
                .unwrap()
                .mixer
                .unwrap()
                .buses[0]
                .device,
            None
        );
    }

    #[test]
    fn click_mute_and_solo_round_trip_and_restore() {
        let mut project = example();
        project.click_enabled = false;
        project.click_solo = true;
        let json = serde_json::to_value(&project).unwrap();
        let restored: Project = serde_json::from_value(json.clone()).unwrap();
        let monitor = LoopMonitor::default();
        let mut engine = restored.prepare(8000, monitor.clone());
        engine.publish_status();
        assert!(!monitor.read().click_enabled);
        assert!(monitor.read().click_solo);
        let mut legacy = json;
        legacy.as_object_mut().unwrap().remove("click_solo");
        assert!(
            !serde_json::from_value::<Project>(legacy)
                .unwrap()
                .click_solo
        );
    }

    #[test]
    fn saved_song_loads_and_prepares_with_the_current_format() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/saved_projects/dammit.rustsynth.json"
        );
        let project = Project::read(path).unwrap();
        assert_eq!(project.version, config::PROJECT_FORMAT_VERSION);
        assert_eq!(project.tracks.len(), 9);
        assert_eq!(project.synths.len(), 7);
        let mut engine = project.prepare(48_000, LoopMonitor::default());
        engine.handle(SynthEvent::PlayLoop(project.settings));
        assert!((0..48_000).any(|_| engine.next_sample().abs() > 0.001));
    }

    #[test]
    fn synth_amplitude_is_saved_and_older_projects_retain_their_previous_level() {
        let mut project = example();
        project.synths[0].settings.amplitude = 0.3;
        let mut json = serde_json::to_value(&project).unwrap();
        assert_eq!(
            serde_json::from_value::<Project>(json.clone())
                .unwrap()
                .synths[0]
                .settings
                .amplitude,
            0.3
        );
        json["synths"][0]["settings"]
            .as_object_mut()
            .unwrap()
            .remove("amplitude");
        let legacy: Project = serde_json::from_value(json).unwrap();
        assert_eq!(
            legacy.synths[0].settings.amplitude,
            config::LIVE_NOTE_AMPLITUDE
        );
        project.synths[0].settings.amplitude = config::MAX_SYNTH_AMPLITUDE + 1.0;
        assert!(project.validate().unwrap_err().contains("amplitude"));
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
        let restored: Project =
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
        let settings = project.synths[0].settings;
        for id in 8..=7 + config::MAX_SYNTHS_PER_INPUT as u8 {
            project.synths.push(ProjectSynth {
                id,
                name: format!("Synth {id}"),
                settings,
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
        let restored: Project = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored.note_routes, project.note_routes);
        assert_eq!(
            restored.tracks[0].input,
            Some(crate::input::SECOND_INPUT_ID)
        );
        let mut engine = restored.prepare(8000, LoopMonitor::default());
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
        let legacy: Project = serde_json::from_value(json).unwrap();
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
    fn projects_preserve_custom_mixer_routes_and_old_files_use_default_routing() {
        let mut project = example();
        let mut config = crate::mixer::MixerConfig::default();
        config.buses[0].outputs = [Some(4), Some(5)];
        config.add_input(crate::mixer::Source::Track(9));
        config.inputs[0].sends[0].pan = -1.0;
        project.mixer = Some(config.clone());
        project.validate().unwrap();
        let json = serde_json::to_value(&project).unwrap();
        let restored: Project = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored.mixer.as_ref().unwrap(), &config);
        assert!(config.validate(2).is_err());
        let mut engine = restored.prepare(8000, LoopMonitor::default());
        engine.configure_outputs(6, config).unwrap();
        engine.handle(SynthEvent::PlayLoop(restored.settings));
        let mut audible = false;
        for _ in 0..100 {
            let mut frame = [0.0; 6];
            engine.next_frame(&mut frame);
            assert_eq!([frame[0], frame[1], frame[2], frame[4], frame[5]], [0.0; 5]);
            audible |= frame[3] != 0.0;
        }
        assert!(audible);
        let mut legacy = json;
        legacy.as_object_mut().unwrap().remove("mixer");
        assert!(
            serde_json::from_value::<Project>(legacy)
                .unwrap()
                .mixer
                .is_none()
        );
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
        project.synths[0].settings.env = Adsr::new(config::MAX_ATTACK_SEC + 1.0, 0.0, 1.0, 0.0);
        assert!(project.validate().unwrap_err().contains("envelope attack"));
        project.synths[0].settings.env = Adsr::default();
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
        project.synths[0].id = 255;
        project.selected_synth = 255;
        project.tracks[0].id = 255;
        project.tracks[0].synth_id = 255;
        project.validate().unwrap();
        let mut json = serde_json::to_value(&project).unwrap();
        json["synths"][0]["id"] = serde_json::json!(256);
        assert!(serde_json::from_value::<Project>(json).is_err());
    }

    #[test]
    fn solo_is_saved_and_older_projects_default_to_unsoloed() {
        let mut p = example();
        p.tracks[0].solo = true;
        let mut json = serde_json::to_value(&p).unwrap();
        assert!(
            serde_json::from_value::<Project>(json.clone())
                .unwrap()
                .tracks[0]
                .solo
        );
        json["tracks"][0].as_object_mut().unwrap().remove("solo");
        assert!(!serde_json::from_value::<Project>(json).unwrap().tracks[0].solo);
    }

    #[test]
    fn json_round_trip_restores_audio_routing_and_rescales_timing() {
        let original = example();
        let json = serde_json::to_string_pretty(&original).unwrap();
        let restored: Project = serde_json::from_str(&json).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored.synths[0].name, "Bass");
        for rate in [8000, 16000] {
            let mut engine = restored.prepare(rate, LoopMonitor::default());
            engine.handle(SynthEvent::PlayLoop(restored.settings));
            let audio: Vec<_> = (0..rate / 5).map(|_| engine.next_sample()).collect();
            assert!(audio[..(rate / 10) as usize].iter().any(|v| v.abs() > 0.01));
            assert!(
                audio[(rate / 10 + rate / 100) as usize..]
                    .iter()
                    .all(|v| *v == 0.0)
            );
            let mut reference = crate::synth::Synth::new(8, Waveform::Sine, VoiceMode::Polyphonic);
            reference.set_envelope(original.synths[0].settings.env);
            let freq = 440.0 * 2.0_f64.powf((36.0 - 69.0) / 12.0);
            reference.note_on(60, freq, 0.5, 0.25, rate);
            for sample in audio.iter().take((rate / 10) as usize) {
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
        p.tracks[0].synth_id = 100;
        assert!(p.validate().is_err());
        p.tracks[0].synth_id = 7;
        p.tracks[0].events[1].position_beats = 1.0;
        assert!(p.validate().is_err());
        p.tracks[0].events[1].position_beats = 0.5;
        p.tracks[0].events.pop();
        assert!(p.validate().is_err());
        assert!(serde_json::from_str::<Project>("not json").is_err());
    }
    #[test]
    fn disk_save_is_reloadable_and_can_replace_an_existing_project() {
        let path = std::env::temp_dir().join(format!(
            "rustsynth-project-test-{}.json",
            std::process::id()
        ));
        let path = path.to_str().unwrap();
        let mut p = example();
        p.write(path).unwrap();
        p.synths[0].name = "Edited".into();
        p.write(path).unwrap();
        assert_eq!(Project::read(path).unwrap().synths[0].name, "Edited");
        assert_eq!(
            Project::read(&format!("{path}.bak")).unwrap().synths[0].name,
            "Bass"
        );
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(format!("{path}.bak")).unwrap();
    }
}
