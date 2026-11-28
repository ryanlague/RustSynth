//! Versioned, editable recordings. Disk I/O and preparation run on the UI thread.
use crate::config;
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
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
    pub volume: f32,
    pub events: Vec<RecordedEvent>,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Project {
    pub version: u32,
    pub sample_rate: u32,
    pub settings: LoopSettings,
    pub click_enabled: bool,
    pub selected_synth: u8,
    pub synths: Vec<ProjectSynth>,
    pub tracks: Vec<ProjectTrack>,
}
impl Project {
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
        let mut ids = [false; config::NOTE_ID_COUNT];
        for synth in &self.synths {
            let s = synth.settings;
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
        let length = f64::from(self.settings.beats);
        let mut tracks = [false; config::NOTE_ID_COUNT];
        for track in &self.tracks {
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
                    config::MIDI_MAX_PITCH,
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
                        if pitch > config::MIDI_MAX_PITCH || held[id as usize] {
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
            version: 2,
            sample_rate: 8000,
            settings: LoopSettings {
                bpm: 300.0,
                beats: 1,
            },
            click_enabled: false,
            selected_synth: 7,
            synths: vec![ProjectSynth {
                id: 7,
                name: "Bass".into(),
                settings: SynthSettings {
                    waveform: Waveform::Sine,
                    mode: VoiceMode::Polyphonic,
                    env: Adsr::new(0.0, 0.0, 1.0, 0.005),
                    octave_shift: -2,
                },
            }],
            tracks: vec![ProjectTrack {
                id: 9,
                synth_id: 7,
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
        p.version = 3;
        assert!(p.validate().is_err());
        p.version = 2;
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
