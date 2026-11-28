use crate::config;
use std::sync::mpsc::Sender;

use eframe::egui::{self, Event, Key};

use crate::{
    envelope::Adsr,
    keyboard::Keys,
    live_engine::{Instrument, LoopMonitor, LoopStatus, LoopTrack, SynthSettings},
    looper::{LoopSettings, LoopState},
    oscilloscope::Oscilloscope,
    presets::{SynthPreset, synth_presets},
    synth::VoiceMode,
    synth_event::SynthEvent,
    waveform::Waveform,
};

type NamedSynth = crate::project::ProjectSynth;

type SaveReply = Result<Box<crate::project::Project>, String>;
type PendingSave = (String, std::sync::mpsc::Receiver<SaveReply>);

struct SynthApp {
    sender: Sender<SynthEvent>,
    keys: Keys,
    waveform: Waveform,
    voice_mode: VoiceMode,
    env: Adsr,
    octave_shift: i8,
    focused: bool,
    show_how_to: bool,
    show_project: bool,
    synth_expanded: bool,
    scope: Oscilloscope,
    scope_samples: Vec<f32>,
    trigger_enabled: bool,
    loop_monitor: LoopMonitor,
    loop_status: LoopStatus,
    loop_settings: LoopSettings,
    click_enabled: bool,
    synths: Vec<NamedSynth>,
    selected_synth: u8,
    selected_track: Option<u8>,
    project_path: String,
    project_message: String,
    project_error: bool,
    pending_save: Option<PendingSave>,
    pending_load: Option<std::sync::mpsc::Receiver<Box<crate::live_engine::LiveEngine>>>,
}

impl SynthApp {
    fn new(
        sender: Sender<SynthEvent>,
        waveform: Waveform,
        voice_mode: VoiceMode,
        scope: Oscilloscope,
        env: Adsr,
    ) -> Self {
        Self {
            sender,
            keys: Keys::default(),
            waveform,
            voice_mode,
            env,
            octave_shift: 0,
            focused: true,
            show_how_to: false,
            show_project: false,
            synth_expanded: true,
            scope_samples: vec![0.0; scope.sample_count()],
            scope,
            trigger_enabled: false,
            loop_monitor: LoopMonitor::default(),
            loop_status: LoopStatus::default(),
            loop_settings: LoopSettings::default(),
            click_enabled: true,
            synths: vec![NamedSynth {
                id: 1,
                name: "Synth 1".into(),
                settings: SynthSettings {
                    octave_shift: 0,
                    waveform,
                    mode: voice_mode,
                    env,
                },
            }],
            selected_synth: 1,
            selected_track: None,
            project_path: "saved_projects/recording.rustsynth.json".into(),
            project_message: String::new(),
            project_error: false,
            pending_save: None,
            pending_load: None,
        }
    }

    fn poll_project(&mut self) {
        if let Some((path, receiver)) = &self.pending_save {
            match receiver.try_recv() {
                Ok(result) => {
                    self.project_message = match result.and_then(|p| p.write(path)) {
                        Ok(()) => {
                            self.show_project = false;
                            self.project_error = false;
                            format!("Saved {path}")
                        }
                        Err(e) => {
                            self.project_error = true;
                            format!("Save failed: {e}")
                        }
                    };
                    self.pending_save = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.project_error = true;
                    self.project_message = "Audio disconnected".into();
                    self.pending_save = None;
                }
                Err(_) => {}
            }
        }
        if let Some(receiver) = &self.pending_load {
            match receiver.try_recv() {
                Ok(old_engine) => {
                    drop(old_engine);
                    self.pending_load = None;
                    self.project_error = false;
                    self.project_message = format!(
                        "Loaded {} tracks. Press Play to hear the recording.",
                        self.loop_monitor.read_tracks().len()
                    );
                    self.show_project = false;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.pending_load = None;
                    self.project_error = true;
                    self.project_message = "Audio disconnected".into();
                }
                Err(_) => {}
            }
        }
    }
    fn save_project(&mut self) {
        use crate::project::{Project, ProjectTrack};
        let project = Box::new(Project {
            version: config::PROJECT_FORMAT_VERSION,
            sample_rate: self.loop_status.sample_rate,
            settings: self.loop_settings,
            click_enabled: self.click_enabled,
            selected_synth: self.selected_synth,
            synths: self.synths.clone(),
            tracks: self
                .loop_monitor
                .read_tracks()
                .iter()
                .map(|t| ProjectTrack {
                    id: t.id,
                    synth_id: t.synth_id,
                    muted: t.muted,
                    solo: t.solo,
                    volume: t.volume,
                    events: Vec::with_capacity(config::RECORDING_CAPACITY),
                })
                .collect(),
        });
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        if self
            .sender
            .send(SynthEvent::Snapshot(project, sender))
            .is_ok()
        {
            self.pending_save = Some((self.project_path.clone(), receiver));
            self.project_error = false;
            self.project_message = "Saving…".into();
        } else {
            self.project_error = true;
            self.project_message = "Audio disconnected".into();
        }
    }
    fn load_project(&mut self) -> Result<(), String> {
        let project = crate::project::Project::read(&self.project_path)
            .map_err(|e| format!("{}: {e}", self.project_path))?;
        let replacement = project.prepare(self.loop_status.sample_rate, self.loop_monitor.clone());
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        self.sender
            .send(SynthEvent::ReplaceEngine(replacement, sender))
            .map_err(|_| "Audio disconnected".to_string())?;
        self.keys.clear();
        self.selected_track = None;
        self.loop_monitor.replace_tracks(&project);
        self.loop_settings = project.settings;
        self.click_enabled = project.click_enabled;
        self.selected_synth = project.selected_synth;
        let settings = project
            .synths
            .iter()
            .find(|s| s.id == project.selected_synth)
            .unwrap()
            .settings;
        self.waveform = settings.waveform;
        self.voice_mode = settings.mode;
        self.env = settings.env;
        self.octave_shift = settings.octave_shift;
        self.synths = project.synths;
        self.pending_load = Some(receiver);
        self.project_error = false;
        self.project_message = "Loading…".into();
        Ok(())
    }
    fn project_controls(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.label("Project file");
        ui.text_edit_singleline(&mut self.project_path);
        ui.horizontal(|ui| {
            let stopped = self.loop_status.state == LoopState::Stopped;
            if ui
                .add_enabled(stopped, egui::Button::new("Save project"))
                .clicked()
            {
                self.save_project();
            }
            if ui
                .add_enabled(stopped, egui::Button::new("Load project"))
                .clicked()
                && let Err(e) = self.load_project()
            {
                self.project_error = true;
                self.project_message = format!("Load failed: {e}");
            }
            if !stopped {
                ui.weak("Stop playback to save or load.");
            }
        });
        ui.weak("Loading replaces the current session. Save it first if you want to keep it.");
        if !self.project_message.is_empty() {
            ui.colored_label(
                if self.project_error {
                    ui.visuals().error_fg_color
                } else {
                    ui.visuals().text_color()
                },
                &self.project_message,
            );
        }
    }

    fn remember_synth_settings(&mut self) {
        let settings = SynthSettings {
            octave_shift: self.octave_shift,
            waveform: self.waveform,
            mode: self.voice_mode,
            env: self.env,
        };
        self.synths
            .iter_mut()
            .find(|synth| synth.id == self.selected_synth)
            .unwrap()
            .settings = settings;
    }

    fn select_synth(&mut self, id: u8) {
        if self.selected_synth == id {
            return;
        }
        self.selected_track = None;
        let Some(settings) = self
            .synths
            .iter()
            .find(|synth| synth.id == id)
            .map(|synth| synth.settings)
        else {
            return;
        };
        self.keys.clear();
        self.selected_synth = id;
        self.waveform = settings.waveform;
        self.voice_mode = settings.mode;
        self.env = settings.env;
        self.octave_shift = settings.octave_shift;
        let _ = self.sender.send(SynthEvent::SelectSynth(id));
    }

    fn add_synth(&mut self) {
        let Some(id) = (1..=u8::MAX).find(|id| !self.synths.iter().any(|s| s.id == *id)) else {
            self.project_error = true;
            self.project_message = "Cannot add synth: all 255 synth IDs are in use.".into();
            return;
        };
        let settings = SynthSettings {
            octave_shift: self.octave_shift,
            waveform: self.waveform,
            mode: self.voice_mode,
            env: self.env,
        };
        let instrument = Instrument::new(id, settings);
        self.synths.push(NamedSynth {
            id,
            name: format!("Synth {id}"),
            settings,
        });
        let _ = self.sender.send(SynthEvent::AddSynth(instrument));
        self.select_synth(id);
    }

    fn synth_controls(&mut self, ui: &mut egui::Ui) {
        let mut selected = self.selected_synth;
        let name = self
            .synths
            .iter()
            .find(|synth| synth.id == selected)
            .unwrap()
            .name
            .clone();
        ui.horizontal(|ui| {
            ui.label("Synth");
            let selector = egui::ComboBox::from_id_salt("synth_bank")
                .selected_text(name)
                .width(180.0)
                .show_ui(ui, |ui| {
                    for synth in &self.synths {
                        ui.selectable_value(&mut selected, synth.id, &synth.name);
                    }
                });
            if selected != self.selected_synth {
                selector.response.surrender_focus();
            }
            if ui.button("Add synth").clicked() {
                self.add_synth();
                selected = self.selected_synth;
            }
        });
        self.select_synth(selected);
        ui.horizontal(|ui| {
            ui.label("Name");
            let synth = self
                .synths
                .iter_mut()
                .find(|synth| synth.id == self.selected_synth)
                .unwrap();
            ui.text_edit_singleline(&mut synth.name);
        });
        self.preset_controls(ui);
        ui.horizontal(|ui| {
            ui.label("Octave shift");
            let mut shift = self.octave_shift;
            if ui
                .add(
                    egui::DragValue::new(&mut shift)
                        .range(config::MIN_OCTAVE_SHIFT..=config::MAX_OCTAVE_SHIFT)
                        .speed(0.1),
                )
                .changed()
            {
                self.set_octave_shift(shift);
            }
        });
        ui.weak("Edit this synth’s sound. Tracks linked to it share these settings.");
    }

    fn apply_preset(&mut self, preset: SynthPreset) {
        let current = SynthSettings {
            octave_shift: self.octave_shift,
            waveform: self.waveform,
            mode: self.voice_mode,
            env: self.env,
        };
        if current == preset.settings {
            return;
        }
        self.keys.clear();
        self.waveform = preset.settings.waveform;
        self.voice_mode = preset.settings.mode;
        self.env = preset.settings.env;
        self.octave_shift = preset.settings.octave_shift;
        self.remember_synth_settings();
        let _ = self
            .sender
            .send(SynthEvent::SetSynthSettings(preset.settings));
    }

    fn preset_controls(&mut self, ui: &mut egui::Ui) {
        let presets = synth_presets();
        let settings = SynthSettings {
            octave_shift: self.octave_shift,
            waveform: self.waveform,
            mode: self.voice_mode,
            env: self.env,
        };
        let current_name = presets
            .iter()
            .find(|preset| preset.settings == settings)
            .map(|preset| preset.name)
            .unwrap_or("Custom");
        let mut selected = None;
        ui.horizontal(|ui| {
            ui.label("Preset");
            let selector = egui::ComboBox::from_id_salt("synth_preset")
                .selected_text(current_name)
                .width(180.0)
                .show_ui(ui, |ui| {
                    for preset in presets {
                        if ui
                            .selectable_label(preset.settings == settings, preset.name)
                            .on_hover_text(preset.description)
                            .clicked()
                        {
                            selected = Some(preset);
                        }
                    }
                });
            if selected.is_some() {
                selector.response.surrender_focus();
            }
        });
        if let Some(preset) = selected {
            self.apply_preset(preset);
        }
    }

    fn set_octave_shift(&mut self, shift: i8) {
        let shift = shift.clamp(config::MIN_OCTAVE_SHIFT, config::MAX_OCTAVE_SHIFT);
        if shift != self.octave_shift {
            self.octave_shift = shift;
            self.remember_synth_settings();
            let _ = self.sender.send(SynthEvent::SetOctaveShift(shift));
        }
    }

    fn set_voice_mode(&mut self, voice_mode: VoiceMode) {
        if self.voice_mode != voice_mode {
            self.keys.clear();
            self.voice_mode = voice_mode;
            self.remember_synth_settings();
            let _ = self.sender.send(SynthEvent::SetVoiceMode(voice_mode));
        }
    }

    fn set_waveform(&mut self, waveform: Waveform) {
        if self.waveform != waveform {
            self.waveform = waveform;
            self.remember_synth_settings();
            let _ = self.sender.send(SynthEvent::SetWaveform(waveform));
        }
    }

    fn set_envelope(&mut self, env: Adsr) {
        if self.env != env {
            self.env = env;
            self.remember_synth_settings();
            let _ = self.sender.send(SynthEvent::SetEnvelope(env));
        }
    }

    fn envelope_controls(&mut self, ui: &mut egui::Ui) {
        ui.strong("Envelope");
        let mut attack = self.env.attack_sec();
        let mut decay = self.env.decay_sec();
        let mut sustain = self.env.sustain_level();
        let mut release = self.env.release_sec();
        let mut changed = false;
        changed |= ui
            .add(
                egui::Slider::new(&mut attack, 0.0..=config::MAX_ATTACK_SEC)
                    .text("Attack")
                    .suffix(" s")
                    .max_decimals(3),
            )
            .changed();
        changed |= ui
            .add(
                egui::Slider::new(&mut decay, 0.0..=config::MAX_DECAY_SEC)
                    .text("Decay")
                    .suffix(" s")
                    .max_decimals(3),
            )
            .changed();
        changed |= ui
            .add(
                egui::Slider::new(&mut sustain, 0.0..=1.0)
                    .text("Sustain")
                    .max_decimals(2),
            )
            .changed();
        changed |= ui
            .add(
                egui::Slider::new(&mut release, 0.0..=config::MAX_RELEASE_SEC)
                    .text("Release")
                    .suffix(" s")
                    .max_decimals(3),
            )
            .changed();
        ui.weak("Held notes keep their envelope. Legato keeps it for the connected phrase.");
        if changed {
            self.set_envelope(Adsr::new(attack, decay, sustain, release));
        }
    }

    fn play_loop(&mut self) {
        if self.loop_status.state == LoopState::Stopped && self.loop_settings.is_valid() {
            let _ = self.sender.send(SynthEvent::PlayLoop(self.loop_settings));
        }
    }

    fn select_track(&mut self, id: u8) {
        if let Some(track) = self.loop_monitor.read_tracks().iter().find(|t| t.id == id) {
            self.select_synth(track.synth_id);
            self.selected_track = Some(id);
        }
    }

    fn arm_track(&mut self, id: u8) {
        self.select_track(id);
        if self.loop_status.state != LoopState::Stopped {
            let _ = self.sender.send(SynthEvent::ArmTrack(id));
        }
    }

    fn add_track(&mut self) {
        let tracks = self.loop_monitor.read_tracks();
        let Some(id) = (1..=u8::MAX).find(|id| !tracks.iter().any(|t| t.id == *id)) else {
            self.project_error = true;
            self.project_message = "Cannot add track: all 255 track IDs are in use.".into();
            return;
        };
        // Allocate voices and recording storage here, outside the audio callback.
        let mut track = LoopTrack::new(
            id,
            self.waveform,
            self.voice_mode,
            self.env,
            self.loop_status.sample_rate,
        );
        track.synth_id = self.selected_synth;
        self.loop_monitor.register_track(id);
        self.loop_monitor.assign_synth(id, self.selected_synth);
        let _ = self.sender.send(SynthEvent::AddTrack(track));
    }

    fn track_controls(&mut self, ui: &mut egui::Ui) {
        let tracks = self.loop_monitor.read_tracks();
        egui::ScrollArea::vertical()
            .id_salt("tracks")
            .max_height(160.0)
            .show(ui, |ui| {
                for mut track in tracks {
                    ui.push_id(track.id, |ui| {
                        let row = ui.horizontal(|ui| {
                            ui.spacing_mut().slider_width = 60.0;
                            if ui
                                .selectable_label(
                                    self.selected_track == Some(track.id),
                                    format!("Track {}", track.id),
                                )
                                .clicked()
                            {
                                self.select_track(track.id);
                            }
                            let state = match track.state {
                                LoopState::Recording => "Recording",
                                _ if track.armed => "Armed",
                                LoopState::Playing => "Playing",
                                LoopState::Stopped => "Stopped",
                            };
                            ui.weak(state);
                            if track.recording_full {
                                ui.colored_label(ui.visuals().error_fg_color, "Recording full")
                                    .on_hover_text("Recording capacity reached. Some note presses were not recorded. Start a new take to clear this warning.");
                            }
                            let previous_synth = track.synth_id;
                            let name = self
                                .synths
                                .iter()
                                .find(|synth| synth.id == track.synth_id)
                                .map(|synth| synth.name.as_str())
                                .unwrap_or("Synth 1");
                            egui::ComboBox::from_id_salt("track_synth")
                                .selected_text(name)
                                .width(95.0)
                                .show_ui(ui, |ui| {
                                    for synth in &self.synths {
                                        ui.selectable_value(
                                            &mut track.synth_id,
                                            synth.id,
                                            &synth.name,
                                        );
                                    }
                                });
                            if previous_synth != track.synth_id {
                                self.loop_monitor.assign_synth(track.id, track.synth_id);
                                if self.selected_track == Some(track.id) {
                                    self.select_synth(track.synth_id);
                                    self.selected_track = Some(track.id);
                                }
                                let _ = self.sender.send(SynthEvent::TrackSynth {
                                    id: track.id,
                                    synth_id: track.synth_id,
                                });
                            }
                            let can_record = self.loop_status.state != LoopState::Stopped
                                && track.state != LoopState::Recording
                                && !track.armed;
                            if ui
                                .add_enabled(can_record, egui::Button::new("Record"))
                                .clicked()
                            {
                                self.arm_track(track.id);
                            }
                            if ui.checkbox(&mut track.solo, "Solo").changed() {
                                let _ = self.sender.send(SynthEvent::SoloTrack {
                                    id: track.id,
                                    solo: track.solo,
                                });
                            }
                            if ui.checkbox(&mut track.muted, "Mute").changed() {
                                let _ = self.sender.send(SynthEvent::MuteTrack {
                                    id: track.id,
                                    muted: track.muted,
                                });
                            }
                            if ui
                                .add(
                                    egui::Slider::new(&mut track.volume, 0.0..=1.0)
                                        .show_value(false)
                                        .text("Volume"),
                                )
                                .changed()
                            {
                                let _ = self.sender.send(SynthEvent::TrackVolume {
                                    id: track.id,
                                    volume: track.volume,
                                });
                            }
                            if ui.button("Delete").clicked() {
                                if self.selected_track == Some(track.id) {
                                    self.selected_track = None;
                                }
                                self.loop_monitor.remove_track(track.id);
                                let _ = self.sender.send(SynthEvent::DeleteTrack(track.id));
                            }
                        });
                        // Clicking any part of the row selects its linked instrument.
                        if ui.input(|i| {
                            i.pointer.any_click()
                                && i.pointer
                                    .interact_pos()
                                    .is_some_and(|p| row.response.rect.contains(p))
                        }) {
                            self.select_track(track.id);
                        }
                    });
                }
            });
        if ui.button("Add track").clicked() {
            self.add_track();
        }
    }

    fn loop_controls(&mut self, ui: &mut egui::Ui) {
        ui.strong("Loop");
        let stopped = self.loop_status.state == LoopState::Stopped;
        ui.horizontal(|ui| {
            ui.label("BPM");
            if ui
                .add(
                    egui::DragValue::new(&mut self.loop_settings.bpm)
                        .range(config::MIN_BPM..=config::MAX_BPM)
                        .speed(0.1)
                        .max_decimals(1),
                )
                .changed()
            {
                let _ = self.sender.send(SynthEvent::SetBpm(self.loop_settings.bpm));
            }
            ui.add_enabled_ui(stopped, |ui| {
                ui.label("Beats");
                ui.add(
                    egui::DragValue::new(&mut self.loop_settings.beats)
                        .range(config::MIN_LOOP_BEATS..=config::MAX_LOOP_BEATS),
                );
            });
            if ui.checkbox(&mut self.click_enabled, "Click").changed() {
                let _ = self.sender.send(SynthEvent::SetClick(self.click_enabled));
            }
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(stopped, egui::Button::new("Play")).clicked() {
                self.play_loop();
            }
            if ui
                .add_enabled(!stopped, egui::Button::new("Stop"))
                .clicked()
            {
                let _ = self.sender.send(SynthEvent::StopLoop);
            }
            ui.weak("Each track records on the next loop boundary.");
        });
        let progress = self.loop_status.position as f32 / self.loop_status.length.max(1) as f32;
        let state = match self.loop_status.state {
            LoopState::Stopped => "Stopped",
            LoopState::Recording => "Recording",
            LoopState::Playing if self.loop_status.armed => "Armed: recording next loop",
            LoopState::Playing => "Playing",
        };
        let text = if stopped {
            format!(
                "{state} · {:.1} seconds",
                self.loop_settings.beats as f64 * 60.0 / self.loop_settings.bpm
            )
        } else {
            let beat = (progress * self.loop_status.settings.beats as f32) as u32 + 1;
            format!(
                "{state} · beat {beat} / {}",
                self.loop_status.settings.beats
            )
        };
        ui.add(egui::ProgressBar::new(progress).text(text));
        ui.weak("Play starts the click. Record replaces only that track’s take.");
        self.track_controls(ui);
    }

    fn release_all(&mut self) {
        self.keys.clear();
        let _ = self.sender.send(SynthEvent::AllOff);
    }

    // Releases are handled even while a UI control owns keyboard focus.
    // Otherwise opening the selector while holding a note could leave it stuck.
    fn handle_input(&mut self, events: &[Event], focused: bool, ui_has_keyboard: bool) -> bool {
        if !focused {
            if self.focused || self.keys.held_count() > 0 {
                self.release_all();
            }
            self.focused = false;
            return false;
        }
        self.focused = true;

        for event in events {
            match event {
                Event::WindowFocused(false) => self.release_all(),
                Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat,
                    modifiers,
                } => {
                    let key = physical_key.unwrap_or(*key);
                    if *pressed {
                        if ui_has_keyboard || modifiers.alt || modifiers.mac_cmd {
                            continue;
                        }
                        if *repeat {
                            continue;
                        }
                        if key == Key::Escape {
                            self.release_all();
                            return true;
                        }
                        let waveform = match key {
                            Key::Num1 => Some(Waveform::Sine),
                            Key::Num2 => Some(Waveform::Triangle),
                            Key::Num3 => Some(Waveform::Square),
                            Key::Num4 => Some(Waveform::Sawtooth),
                            Key::Num5 => Some(Waveform::WhiteNoise),
                            Key::Num6 => Some(Waveform::FilteredNoise),
                            Key::Num7 => Some(Waveform::Kick),
                            _ => None,
                        };
                        if let Some(waveform) = waveform {
                            self.set_waveform(waveform);
                            continue;
                        }
                    }
                    if let Some(event) =
                        self.keys
                            .handle(key, *pressed, *repeat, modifiers.shift, modifiers.ctrl)
                    {
                        let _ = self.sender.send(event);
                    }
                }
                _ => {}
            }
        }
        false
    }
}

impl SynthApp {
    fn update_ui(&mut self, ctx: &egui::Context) {
        let project_was_open = self.show_project;
        self.poll_project();
        if project_was_open && !self.show_project {
            ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
        }
        // Save the original events before widgets consume navigation keys.
        let (events, focused, closing) = ctx.input(|input| {
            (
                input.events.clone(),
                input.focused,
                input.viewport().close_requested(),
            )
        });
        let captured_before = self.show_how_to
            || self.show_project
            || ctx.wants_keyboard_input()
            || egui::Popup::is_any_open(ctx);
        self.loop_status = self.loop_monitor.read();
        let mut selected_waveform = self.waveform;
        let mut selected_voice_mode = self.voice_mode;
        let mut edited_synth = self.selected_synth;
        self.scope
            .snapshot(&mut self.scope_samples, self.trigger_enabled);
        ctx.request_repaint_after(std::time::Duration::from_millis(
            config::UI_REPAINT_INTERVAL_MS,
        ));

        egui::TopBottomPanel::top("app_header").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("RustSynth");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button("☰", |ui| {
                        if ui.button("Save / Load").clicked() {
                            self.show_project = true;
                            self.show_how_to = false;
                            self.release_all();
                            ui.close();
                        }
                        if ui.button("How to").clicked() {
                            self.show_project = false;
                            self.show_how_to = true;
                            self.release_all();
                            ui.close();
                        }
                    })
                    .response
                    .on_hover_text("Menu");
                });
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt("main_controls").show(ui, |ui| {
            if self.pending_save.is_some() || self.pending_load.is_some() { ui.disable(); }
            ui.add_space(12.0);
            ui.label("A small synthesizer, built in Rust.");
            ui.horizontal_wrapped(|ui| {
                let label = if self.synth_expanded { "▼ Synths" } else { "▶ Synths" };
                if ui.button(label).clicked() { self.synth_expanded = !self.synth_expanded; }
                if !self.synth_expanded {
                    let mut selected = self.selected_synth;
                    for synth in &self.synths {
                        ui.selectable_value(&mut selected, synth.id, &synth.name);
                    }
                    self.select_synth(selected);
                    selected_waveform = self.waveform;
                    selected_voice_mode = self.voice_mode;
                    edited_synth = self.selected_synth;
                }
            });
            if self.synth_expanded {
                self.synth_controls(ui);
                selected_waveform = self.waveform;
                selected_voice_mode = self.voice_mode;
                edited_synth = self.selected_synth;
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.label("Waveform");
                let selector = egui::ComboBox::from_id_salt("waveform")
                    .selected_text(selected_waveform.name())
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for waveform in [
                            Waveform::Sine,
                            Waveform::Triangle,
                            Waveform::Square,
                            Waveform::Sawtooth,
                            Waveform::WhiteNoise,
                            Waveform::FilteredNoise,
                            Waveform::Kick,
                        ] {
                            ui.selectable_value(&mut selected_waveform, waveform, waveform.name());
                        }
                    });
                if selected_waveform != self.waveform {
                    selector.response.surrender_focus();
                }
                ui.weak("1 / 2 / 3 / 4 / 5 / 6 / 7");
            });
            ui.horizontal(|ui| {
                ui.label("Voice mode");
                let selector = egui::ComboBox::from_id_salt("voice_mode")
                    .selected_text(selected_voice_mode.name())
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for mode in [VoiceMode::Polyphonic, VoiceMode::Monophonic, VoiceMode::Legato] {
                            ui.selectable_value(&mut selected_voice_mode, mode, mode.name());
                        }
                    });
                if selected_voice_mode != self.voice_mode {
                    selector.response.surrender_focus();
                }
                selector.response.on_hover_text("Polyphonic: chords. Monophonic: one note with a retriggered envelope. Legato: one note with a continuous envelope. Changes affect only this synth and its linked tracks. Changing mode releases their notes; the shared loop clock keeps running.");
            });
            ui.add_space(12.0);
            self.envelope_controls(ui);
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.weak(format!("Live output · {} ms · {}× display gain", config::SCOPE_WINDOW_MS, config::SCOPE_DISPLAY_GAIN));
                ui.checkbox(&mut self.trigger_enabled, "Stabilize")
                    .on_hover_text("Align the display to the lowest sounding voice, including release tails. Chords may still move. This does not change the audio.");
            });
            waveform_preview(ui, &self.scope_samples);
            ui.add_space(12.0);
            self.loop_controls(ui);
            if self.loop_status.voice_limit_reached {
                ui.colored_label(ui.visuals().error_fg_color, format!("Voice limit reached ({} voices per synth/track). Earlier notes were replaced.", config::LIVE_VOICES));
            }
            if !self.project_message.is_empty() {
                ui.colored_label(if self.project_error { ui.visuals().error_fg_color } else { ui.visuals().text_color() }, &self.project_message);
            }
            });
        });

        let modal_was_open = self.show_how_to || self.show_project;
        if self.show_project {
            let modal = egui::Modal::new(egui::Id::new("save_load_project")).show(ctx, |ui| {
                ui.set_width(440.0);
                ui.heading("Save / Load project");
                ui.add_enabled_ui(
                    self.pending_save.is_none() && self.pending_load.is_none(),
                    |ui| {
                        self.project_controls(ui);
                    },
                );
                ui.add_space(8.0);
                if ui.button("Close").clicked() {
                    ui.close();
                }
            });
            if modal.should_close() {
                self.show_project = false;
                ctx.memory_mut(|memory| {
                    if let Some(id) = memory.focused() {
                        memory.surrender_focus(id);
                    }
                });
            }
        }
        if self.show_how_to {
            let modal = egui::Modal::new(egui::Id::new("how_to")).show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.heading("Play with your keyboard");
                ui.add_space(8.0);
                ui.monospace("Black keys    W  E     T  Y  U     O  P");
                ui.monospace("White keys   A  S  D  F  G  H  J  K  L  ;  '");
                ui.label("Shift: octave up. Control: octave down. Hold multiple keys for chords.");
                ui.label("Click a track to play its synth. Keys 1–7 select a waveform.");
                ui.label("Escape closes this help. Outside menus and help, Escape exits the app.");
                ui.add_space(8.0);
                if ui.button("Close").clicked() {
                    ui.close();
                }
            });
            if modal.should_close() {
                self.show_how_to = false;
                ctx.memory_mut(|memory| {
                    if let Some(id) = memory.focused() {
                        memory.surrender_focus(id);
                    }
                });
            }
        }

        if edited_synth == self.selected_synth && self.pending_load.is_none() {
            self.set_waveform(selected_waveform);
            self.set_voice_mode(selected_voice_mode);
        }
        let captured = modal_was_open
            || captured_before
            || ctx.wants_keyboard_input()
            || egui::Popup::is_any_open(ctx)
            || self.pending_load.is_some()
            || self.pending_save.is_some();
        let previous = self.waveform;
        let held_before = self.keys.held_count();
        let close = self.handle_input(&events, focused, captured);
        if previous != self.waveform || held_before != self.keys.held_count() {
            ctx.request_repaint();
        }
        if closing || close {
            self.release_all();
            let _ = self.sender.send(SynthEvent::Shutdown);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for SynthApp {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.update_ui(ctx);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.release_all();
        let _ = self.sender.send(SynthEvent::Shutdown);
    }
}

fn waveform_preview(ui: &mut egui::Ui, samples: &[f32]) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 76.0), egui::Sense::hover());
    let color = ui.visuals().selection.bg_fill;
    // Display gain preserves visible attack/release and relative loudness.
    // Only the display is clipped; playback samples are untouched.
    let points = samples
        .iter()
        .enumerate()
        .map(|(index, &sample)| {
            let progress = index as f32 / (samples.len() - 1) as f32;
            egui::pos2(
                rect.left() + progress * rect.width(),
                rect.center().y
                    - (sample * config::SCOPE_DISPLAY_GAIN).clamp(-1.0, 1.0)
                        * (rect.height() * 0.45),
            )
        })
        .collect();
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    ui.painter()
        .add(egui::Shape::line(points, egui::Stroke::new(2.0_f32, color)));
}

pub(crate) fn run(
    sender: Sender<SynthEvent>,
    waveform: Waveform,
    voice_mode: VoiceMode,
    scope: Oscilloscope,
    env: Adsr,
    loop_monitor: LoopMonitor,
) {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([680.0, 820.0])
            .with_min_inner_size([620.0, 780.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RustSynth",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            let mut app = SynthApp::new(sender, waveform, voice_mode, scope, env);
            app.loop_monitor = loop_monitor;
            Ok(Box::new(app))
        }),
    )
    .expect("Could not run synth UI");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn exhausted_byte_ids_report_errors_and_deleted_track_ids_are_reusable() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        let settings = app.synths[0].settings;
        app.synths = (1..=u8::MAX)
            .map(|id| NamedSynth {
                id,
                name: format!("Synth {id}"),
                settings,
            })
            .collect();
        app.add_synth();
        assert!(app.project_message.contains("255 synth IDs"));
        assert!(receiver.try_recv().is_err());
        for id in 2..=u8::MAX {
            app.loop_monitor.register_track(id);
        }
        app.add_track();
        assert!(app.project_message.contains("255 track IDs"));
        assert!(receiver.try_recv().is_err());
        app.loop_monitor.remove_track(128);
        app.add_track();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::AddTrack(_)
        ));
        assert_eq!(app.loop_monitor.read_tracks().last().unwrap().id, 128);
    }

    #[test]
    fn loading_from_the_modal_updates_tracks_closes_help_and_reports_success() {
        let path =
            std::env::temp_dir().join(format!("rustsynth-ui-load-{}.json", std::process::id()));
        let project = serde_json::json!({
            "version":2,"sample_rate":48000,"settings":{"bpm":160.0,"beats":16},
            "click_enabled":false,"selected_synth":7,
            "synths":[{"id":7,"name":"Loaded bass","settings":{
                "waveform":"Sine","mode":"Polyphonic","octave_shift":-2,
                "env":{"attack_sec":0.0,"decay_sec":0.0,"sustain_level":1.0,"release_sec":0.01}
            }}],
            "tracks":[{"id":9,"synth_id":7,"muted":false,"volume":1.0,
                "events":[{"position_beats":0.0,"event":{"On":{"id":60,"pitch":60}}},
                          {"position_beats":1.0,"event":{"Off":{"id":60}}}]}]
        });
        std::fs::write(&path, serde_json::to_vec(&project).unwrap()).unwrap();
        let (sender, receiver) = mpsc::channel();
        let monitor = LoopMonitor::default();
        let mut engine = crate::live_engine::LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            48000,
            monitor.clone(),
        );
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.loop_monitor = monitor;
        app.show_project = true;
        app.project_path = path.to_str().unwrap().into();
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Load project"));
        assert!(app.pending_load.is_some());
        while let Ok(event) = receiver.try_recv() {
            engine.handle(event);
        }
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        assert!(!app.show_project);
        assert_eq!(app.selected_synth, 7);
        assert_eq!(
            app.loop_settings,
            LoopSettings {
                bpm: 160.0,
                beats: 16
            }
        );
        assert_eq!(app.loop_monitor.read_tracks()[0].id, 9);
        text_position(
            &output,
            "Loaded 1 tracks. Press Play to hear the recording.",
        );
        app.play_loop();
        while let Ok(event) = receiver.try_recv() {
            engine.handle(event);
        }
        assert!((0..100).any(|_| engine.next_sample() != 0.0));
        app.show_project = true;
        std::fs::remove_file(&path).unwrap();
        // A missing file must leave the loaded session intact and show its error.
        app.loop_status.state = LoopState::Stopped;
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Load project"));
        assert!(app.show_project);
        assert!(app.project_message.starts_with("Load failed:"));
        assert_eq!(app.selected_synth, 7);
    }

    #[test]
    fn save_load_menu_opens_project_modal_and_escape_only_closes_it() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        assert!(
            !output.shapes.iter().any(
                |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.job.text=="Project file")
            )
        );
        click(&mut app, &ctx, text_position(&output, "☰"));
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Save / Load"));
        assert!(app.show_project);
        assert!(matches!(receiver.try_recv().unwrap(), SynthEvent::AllOff));
        let output = draw(&mut app, &ctx, vec![key(Key::A, true)]);
        text_position(&output, "Save project");
        text_position(&output, "Load project");
        assert_eq!(app.project_path, "saved_projects/recording.rustsynth.json");
        assert!(receiver.try_recv().is_err());
        draw(&mut app, &ctx, vec![key(Key::Escape, true)]);
        assert!(!app.show_project);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn collapsed_synths_show_names_and_switch_sound_without_changing_settings() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.add_synth();
        app.set_waveform(Waveform::Triangle);
        app.synths[1].name = "Triangle sound".into();
        app.select_synth(1);
        while receiver.try_recv().is_ok() {}
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "▼ Synths"));
        assert!(!app.synth_expanded);
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Live output · 25 ms · 4× display gain");
        text_position(&output, "Stabilize");
        assert!(!output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.job.text=="Waveform" || t.galley.job.text=="Envelope")));
        click(&mut app, &ctx, text_position(&output, "Triangle sound"));
        assert_eq!(app.selected_synth, 2);
        assert_eq!(app.waveform, Waveform::Triangle);
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::SelectSynth(2)
        ));
        assert!(receiver.try_recv().is_err());
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "▶ Synths"));
        assert!(app.synth_expanded);
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Waveform");
        assert_eq!(app.waveform, Waveform::Triangle);
    }

    #[test]
    fn menu_opens_keyboard_help_and_escape_closes_it_without_playing_notes() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "☰"));
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "How to"));
        assert!(app.show_how_to);
        assert!(matches!(receiver.try_recv().unwrap(), SynthEvent::AllOff));
        let output = draw(&mut app, &ctx, vec![key(Key::A, true)]);
        text_position(&output, "Play with your keyboard");
        assert!(receiver.try_recv().is_err());
        draw(&mut app, &ctx, vec![key(Key::Escape, true)]);
        assert!(!app.show_how_to);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn clicking_track_selects_its_sound_and_solo_sends_a_command() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.add_synth();
        app.set_waveform(Waveform::Triangle);
        app.add_track();
        app.select_synth(1);
        while receiver.try_recv().is_ok() {}
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Track 2"));
        assert_eq!(app.selected_track, Some(2));
        assert_eq!(app.waveform, Waveform::Triangle);
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::SelectSynth(2)
        ));
        let output = draw(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            row_text_position(&output, "Track 2", "Solo"),
        );
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::SoloTrack { id: 2, solo: true }
        ));
    }

    #[test]
    fn kick_preset_can_be_selected_from_the_dropdown() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Sine keys"));
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Kick"));
        assert_eq!(app.waveform, Waveform::Kick);
        assert_eq!(app.octave_shift, -2);
        assert_eq!(app.env.sustain_level(), 0.0);
        assert!(
            matches!(receiver.try_recv(), Ok(SynthEvent::SetSynthSettings(settings)) if settings.waveform == Waveform::Kick)
        );
    }

    #[test]
    fn octave_shift_is_copied_and_restored_independently_for_each_synth() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        let bass = synth_presets()
            .into_iter()
            .find(|preset| preset.name == "Bass")
            .unwrap();
        let default_shift = bass.settings.octave_shift;
        let custom_shift = if default_shift != -3 { -3 } else { 2 };
        app.apply_preset(bass);
        assert_eq!(app.octave_shift, default_shift);
        assert!(
            matches!(receiver.try_recv(), Ok(SynthEvent::SetSynthSettings(settings)) if settings.octave_shift == default_shift)
        );
        app.add_synth();
        assert_eq!(app.octave_shift, default_shift);
        assert!(matches!(receiver.try_recv(), Ok(SynthEvent::AddSynth(_))));
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::SelectSynth(2))
        ));
        app.set_octave_shift(custom_shift);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::SetOctaveShift(shift)) if shift == custom_shift
        ));
        app.select_synth(1);
        assert_eq!(app.octave_shift, default_shift);
        app.select_synth(2);
        assert_eq!(app.octave_shift, custom_shift);
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Octave shift");
        text_position(&output, "Custom");
    }

    #[test]
    fn preset_dropdown_updates_the_selected_synth_and_manual_edits_show_custom() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Sine keys"));
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Snare"));
        let event = receiver
            .try_recv()
            .expect("Preset should send its complete settings");
        let SynthEvent::SetSynthSettings(settings) = event else {
            panic!("Expected one atomic settings update");
        };
        assert_eq!(settings.waveform, Waveform::WhiteNoise);
        assert_eq!(settings.env.sustain_level(), 0.0);
        assert_eq!(app.env, settings.env);
        assert_eq!(app.synths[0].settings, settings);
        assert_eq!(app.synths[0].name, "Synth 1");
        assert!(receiver.try_recv().is_err());
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Snare");
        app.set_envelope(Adsr::new(0.02, 0.3, 0.4, 0.5));
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Custom");
    }

    #[test]
    fn synth_bank_add_edit_and_track_assignment_work_through_the_ui() {
        let (sender, receiver) = mpsc::channel();
        let monitor = LoopMonitor::default();
        let mut engine = crate::live_engine::LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8_000,
            monitor.clone(),
        );
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        app.loop_monitor = monitor;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Add synth"));
        let event = receiver.try_recv().unwrap();
        assert!(matches!(&event, SynthEvent::AddSynth(_)));
        engine.handle(event);
        let event = receiver.try_recv().unwrap();
        assert!(matches!(event, SynthEvent::SelectSynth(2)));
        engine.handle(event);
        app.set_waveform(Waveform::WhiteNoise);
        engine.handle(receiver.try_recv().unwrap());
        app.synths[1].name = "Noise".into();
        let output = draw(&mut app, &ctx, vec![]);
        let routing = row_text_position(&output, "Track 1", "Synth 1");
        click(&mut app, &ctx, routing);
        let output = draw(&mut app, &ctx, vec![]);
        let choice = output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.job.text == "Noise"
                {
                    return Some(text.pos + text.galley.size() * 0.5);
                }
                None
            })
            .expect("Routing should offer the new synth");
        click(&mut app, &ctx, choice);
        let mut routed = false;
        while let Ok(event) = receiver.try_recv() {
            routed |= matches!(event, SynthEvent::TrackSynth { id: 1, synth_id: 2 });
            engine.handle(event);
        }
        assert!(routed);
        assert_eq!(app.selected_track, Some(1));
        assert_eq!(app.selected_synth, 2);
        engine.publish_status();
        assert_eq!(app.loop_monitor.read_tracks()[0].synth_id, 2);
        app.select_synth(1);
        assert_eq!(app.waveform, Waveform::Sine);
        engine.handle(receiver.try_recv().unwrap());
        app.select_synth(2);
        assert_eq!(app.waveform, Waveform::WhiteNoise);
        engine.handle(receiver.try_recv().unwrap());
        assert_eq!(app.synths[1].name, "Noise");
    }

    fn row_text_position(output: &egui::FullOutput, row: &str, label: &str) -> egui::Pos2 {
        let row_y = text_position(output, row).y;
        output
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape {
                    let center = text.pos + text.galley.size() * 0.5;
                    if text.galley.job.text == label && (center.y - row_y).abs() < 3.0 {
                        return Some(center);
                    }
                }
                None
            })
            .unwrap_or_else(|| panic!("Missing {label} in {row}"))
    }

    #[test]
    fn add_record_mute_and_delete_preserve_existing_ids_and_reuse_deleted_ids() {
        let (sender, receiver) = mpsc::channel();
        let monitor = LoopMonitor::default();
        let mut engine = crate::live_engine::LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8_000,
            monitor.clone(),
        );
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        app.loop_monitor = monitor;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Add track"));
        let event = receiver.try_recv().unwrap();
        assert!(matches!(&event, SynthEvent::AddTrack(_)));
        engine.handle(event);
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Track 2");
        click(&mut app, &ctx, text_position(&output, "Play"));
        engine.handle(receiver.try_recv().unwrap());
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            row_text_position(&output, "Track 2", "Record"),
        );
        let event = receiver.try_recv().unwrap();
        assert!(matches!(event, SynthEvent::ArmTrack(2)));
        engine.handle(event);
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            row_text_position(&output, "Track 2", "Mute"),
        );
        let event = receiver.try_recv().unwrap();
        assert!(matches!(
            event,
            SynthEvent::MuteTrack { id: 2, muted: true }
        ));
        engine.handle(event);
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            row_text_position(&output, "Track 1", "Delete"),
        );
        let event = receiver.try_recv().unwrap();
        assert!(matches!(event, SynthEvent::DeleteTrack(1)));
        engine.handle(event);
        engine.publish_status();
        let tracks = app.loop_monitor.read_tracks();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, 2);
        assert!(tracks[0].armed && tracks[0].muted);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Add track"));
        engine.handle(receiver.try_recv().unwrap());
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Track 1");
    }

    fn key(key: Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::default(),
        }
    }

    #[test]
    fn control_octave_down_reaches_the_audio_channel() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        let mut event = key(Key::L, true);
        if let Event::Key { modifiers, .. } = &mut event {
            modifiers.ctrl = true;
        }
        app.handle_input(&[event], true, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On { id: 74, pitch: 62 })
        ));
        app.handle_input(&[key(Key::L, false)], true, false);
        assert!(matches!(receiver.try_recv(), Ok(SynthEvent::Off(74))));
    }

    #[test]
    fn loop_controls_send_commands_and_display_audio_status() {
        let (sender, receiver) = mpsc::channel();
        let monitor = LoopMonitor::default();
        let mut engine = crate::live_engine::LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8_000,
            monitor.clone(),
        );
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        app.loop_monitor = monitor;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Click"));
        let event = receiver.try_recv().unwrap();
        assert!(matches!(&event, SynthEvent::SetClick(false)));
        engine.handle(event);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Play"));
        let event = receiver.try_recv().unwrap();
        assert!(matches!(&event, SynthEvent::PlayLoop(_)));
        engine.handle(event);
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        assert_eq!(app.loop_status.state, LoopState::Playing);
        click(&mut app, &ctx, text_position(&output, "Record"));
        let event = receiver.try_recv().unwrap();
        assert!(matches!(&event, SynthEvent::ArmTrack(1)));
        engine.handle(event);
        engine.publish_status();
        draw(&mut app, &ctx, vec![]);
        assert!(app.loop_status.armed);
        for _ in 0..32_000 {
            engine.next_sample();
        }
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        assert_eq!(app.loop_status.state, LoopState::Recording);
        click(&mut app, &ctx, text_position(&output, "Stop"));
        let event = receiver.try_recv().unwrap();
        assert!(matches!(&event, SynthEvent::StopLoop));
        engine.handle(event);
        engine.publish_status();
        draw(&mut app, &ctx, vec![]);
        assert_eq!(app.loop_status.state, LoopState::Stopped);
    }

    #[test]
    fn waveform_changes_send_one_message_and_shortcuts_update_selection() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Triangle,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        assert_eq!(app.waveform, Waveform::Triangle);
        app.set_waveform(Waveform::Triangle);
        assert!(receiver.try_recv().is_err());
        app.set_waveform(Waveform::Square);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::SetWaveform(Waveform::Square))
        ));
        app.handle_input(&[key(Key::Num4, true)], true, false);
        assert_eq!(app.waveform, Waveform::Sawtooth);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::SetWaveform(Waveform::Sawtooth))
        ));
        app.handle_input(&[key(Key::Num5, true)], true, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::SetWaveform(Waveform::WhiteNoise))
        ));
        app.handle_input(&[key(Key::Num6, true)], true, false);
        assert_eq!(app.waveform, Waveform::FilteredNoise);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::SetWaveform(Waveform::FilteredNoise))
        ));
    }

    #[test]
    fn ui_navigation_blocks_note_presses_but_allows_existing_releases() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        app.handle_input(&[key(Key::A, true)], true, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On { id: 60, .. })
        ));
        app.handle_input(
            &[key(Key::S, true), key(Key::Num4, true), key(Key::A, false)],
            true,
            true,
        );
        assert!(matches!(receiver.try_recv(), Ok(SynthEvent::Off(60))));
        assert!(receiver.try_recv().is_err());
        assert_eq!(app.waveform, Waveform::Sine);
        assert_eq!(app.keys.held_count(), 0);
    }

    #[test]
    fn focus_loss_and_exit_release_notes() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        app.handle_input(&[key(Key::A, true)], true, false);
        receiver.try_recv().unwrap();
        app.handle_input(&[], false, false);
        assert!(matches!(receiver.try_recv(), Ok(SynthEvent::AllOff)));
        assert_eq!(app.keys.held_count(), 0);
        assert!(app.handle_input(&[key(Key::Escape, true)], true, false));
        assert!(matches!(receiver.try_recv(), Ok(SynthEvent::AllOff)));
    }

    fn draw(app: &mut SynthApp, ctx: &egui::Context, events: Vec<Event>) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(680.0, 820.0),
                )),
                focused: true,
                events,
                ..Default::default()
            },
            |ctx| app.update_ui(ctx),
        )
    }

    fn text_position(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .find_map(|clipped| {
                if let egui::Shape::Text(text) = &clipped.shape
                    && text.galley.job.text == label
                {
                    return Some(text.pos + text.galley.size() * 0.5);
                }
                None
            })
            .unwrap_or_else(|| panic!("Missing visible label: {label}"))
    }

    fn click(app: &mut SynthApp, ctx: &egui::Context, pos: egui::Pos2) -> egui::FullOutput {
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        draw(app, ctx, vec![Event::PointerMoved(pos), button(true)]);
        draw(app, ctx, vec![Event::PointerMoved(pos), button(false)])
    }

    #[test]
    fn clicking_the_dropdown_selects_a_waveform_and_updates_the_label() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        let selector = text_position(&output, "Sine");
        click(&mut app, &ctx, selector);
        let output = draw(&mut app, &ctx, vec![]);
        let square = text_position(&output, "Square");
        click(&mut app, &ctx, square);
        assert_eq!(app.waveform, Waveform::Square);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::SetWaveform(Waveform::Square))
        ));
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Square");
        assert!(!egui::Popup::is_any_open(&ctx));
        draw(&mut app, &ctx, vec![key(Key::A, true)]);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On { id: 60, pitch: 60 })
        ));
    }

    #[test]
    fn live_trace_uses_captured_output_and_returns_to_a_flat_line() {
        let (sender, _) = mpsc::channel();
        let scope = Oscilloscope::new(160);
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            scope.clone(),
            Adsr::default(),
        );
        let ctx = egui::Context::default();
        scope.capture(&[0.1, -0.1, 0.05, -0.05], 1);
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        assert_eq!(app.scope_samples, [0.1, -0.1, 0.05, -0.05]);
        let trace = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .find_map(|shape| {
                    if let egui::Shape::Path(path) = &shape.shape
                        && !path.closed
                        && path.points.len() == 4
                    {
                        return Some(path.points.clone());
                    }
                    None
                })
                .expect("Live trace should be drawn")
        };
        let points = trace(&output);
        assert!(points[0].y < points[1].y);
        assert!(points[0].x < points[1].x);
        scope.capture(&[0.0; 4], 1);
        let output = draw(&mut app, &ctx, vec![]);
        let points = trace(&output);
        assert!(points.iter().all(|point| point.y == points[0].y));
    }

    #[test]
    fn trigger_toggle_switches_display_mode_without_sending_audio_commands() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        let toggle = text_position(&output, "Stabilize");
        click(&mut app, &ctx, toggle);
        assert!(app.trigger_enabled);
        click(&mut app, &ctx, toggle);
        assert!(!app.trigger_enabled);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn envelope_controls_start_from_the_supplied_setting_and_send_slider_changes() {
        for label in ["Attack", "Decay", "Sustain", "Release"] {
            let (sender, receiver) = mpsc::channel();
            let initial = Adsr::new(0.15, 0.25, 0.5, 0.75);
            let mut app = SynthApp::new(
                sender,
                Waveform::Sine,
                VoiceMode::Polyphonic,
                Oscilloscope::new(48_000),
                initial,
            );
            let ctx = egui::Context::default();
            draw(&mut app, &ctx, vec![]);
            let output = draw(&mut app, &ctx, vec![]);
            assert_eq!(app.env, initial);
            assert!(receiver.try_recv().is_err());
            let label_pos = text_position(&output, label);
            // Sliders start at the panel's left edge, before their value and label.
            let slider_pos = egui::pos2(ctx.style().spacing.slider_width * 0.75, label_pos.y);
            click(&mut app, &ctx, slider_pos);
            let SynthEvent::SetEnvelope(env) =
                receiver.try_recv().expect("Slider should send its setting")
            else {
                panic!("Expected envelope update");
            };
            assert_eq!(env, app.env);
            match label {
                "Attack" => assert_ne!(env.attack_sec(), initial.attack_sec()),
                "Decay" => assert_ne!(env.decay_sec(), initial.decay_sec()),
                "Sustain" => assert_ne!(env.sustain_level(), initial.sustain_level()),
                "Release" => assert_ne!(env.release_sec(), initial.release_sec()),
                _ => unreachable!(),
            }
            assert!((0.0..=1.0).contains(&env.sustain_level()));
        }
    }

    #[test]
    fn voice_mode_selector_starts_from_the_supplied_mode_and_resets_held_keys() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Legato,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        app.set_voice_mode(VoiceMode::Legato);
        assert!(receiver.try_recv().is_err());
        app.handle_input(&[key(Key::A, true)], true, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On { id: 60, .. })
        ));
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Legato"));
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Monophonic"));
        assert_eq!(app.voice_mode, VoiceMode::Monophonic);
        assert_eq!(app.keys.held_count(), 0);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::SetVoiceMode(VoiceMode::Monophonic))
        ));
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Monophonic");
        // A release from before the mode change is ignored; a fresh press works.
        app.handle_input(&[key(Key::A, false)], true, false);
        assert!(receiver.try_recv().is_err());
        app.handle_input(&[key(Key::A, true)], true, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On { id: 60, .. })
        ));
    }
}
