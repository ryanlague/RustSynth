//! Local startup choices. Unsaved work belongs to editor recovery.
use super::*;
use rust_synth_engine::storage::{characters, write_json};
use serde::{Deserialize, Serialize};
use std::path::Path;

type Startup = (String, crate::song::Song);

const PATH: &str = ".studio/preferences.json";

#[derive(Serialize, Deserialize)]
struct Preferences {
    song: Option<String>,
    character: String,
    live: bool,
    source: live_keys::Source,
    locked: Option<Box<SynthSettings>>,
}

impl Preferences {
    fn capture(app: &SynthApp) -> Self {
        let path = Path::new(&app.project_path);
        Self {
            song: path.is_file().then(|| app.project_path.clone()),
            character: app.editor.character_name().to_owned(),
            live: app.live_keys,
            source: app.monitor,
            locked: if app.monitor == live_keys::Source::Lock {
                app.monitored.clone()
            } else {
                None
            },
        }
    }

    fn restore(self, app: &mut SynthApp, startup: Option<Startup>) -> Option<Startup> {
        if let Ok(profile) = characters::get(&self.character) {
            app.editor.set_initial_character(profile);
        }
        app.live_keys = self.live;
        app.monitor = self.source;
        if app.monitor == live_keys::Source::Lock {
            if let Some(patch) = self.locked.filter(|s| s.validate().is_ok()) {
                if let Some(out) = &app.audio_output {
                    out.monitor_sound(Some(*patch), app.keys.presses());
                }
                app.monitored = Some(patch);
            } else {
                app.monitor = live_keys::Source::Follow;
            }
        }
        if startup.is_some() {
            return startup;
        }
        let path = self.song?;
        match songs::read(&path) {
            Ok(song) => Some((path, song)),
            Err(e) => {
                eprintln!("Cannot reopen {path}: {e}");
                None
            }
        }
    }
}

impl SynthApp {
    pub(super) fn save_preferences(&self) {
        if let Err(error) = write_json(PATH, &Preferences::capture(self)) {
            eprintln!("Cannot save Studio preferences: {error}");
        }
    }

    pub(super) fn restore_preferences(&mut self, startup: Option<Startup>) -> Option<Startup> {
        let json = match std::fs::read(PATH) {
            Ok(json) => json,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return startup,
            Err(e) => {
                eprintln!("Cannot read Studio preferences: {e}");
                return startup;
            }
        };
        let prefs = match serde_json::from_slice::<Preferences>(&json) {
            Ok(prefs) => prefs,
            Err(e) => {
                eprintln!("Ignoring invalid Studio preferences: {e}");
                return startup;
            }
        };
        prefs.restore(self, startup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_preferences_keep_the_locked_patch_and_respect_an_explicit_song() {
        let make_app = || {
            SynthApp::new(
                std::sync::mpsc::channel().0,
                Waveform::Sine,
                VoiceMode::Polyphonic,
                Oscilloscope::new(44100),
                Adsr::default(),
            )
        };
        let mut app = make_app();
        app.project_path = songs::default_path("fur_elise");
        app.editor
            .set_initial_character(characters::get("Linnet").unwrap());
        app.live_keys = false;
        app.monitor = live_keys::Source::Lock;
        app.sync_monitor();
        let json = serde_json::to_vec(&Preferences::capture(&app)).unwrap();
        let load = || serde_json::from_slice::<Preferences>(&json).unwrap();
        let mut restored = make_app();
        let (path, _) = load().restore(&mut restored, None).unwrap();
        assert_eq!(path, app.project_path);
        assert_eq!(restored.editor.character_name(), "Linnet");
        assert!(!restored.live_keys);
        assert!(restored.monitor == live_keys::Source::Lock);
        assert_eq!(restored.monitored, app.monitored);
        let explicit = (
            songs::default_path("hey_jude"),
            songs::get("hey_jude").unwrap(),
        );
        assert_eq!(
            load().restore(&mut make_app(), Some(explicit)).unwrap().0,
            songs::default_path("hey_jude")
        );
    }
}
