mod files;
mod live_keys;
mod preferences;
mod transport;
use crate::config;
use crate::editor::{Editor, Tab};
#[cfg(test)]
use crate::presets::{SynthPreset, synth_presets};
use engine::storage::{mixers, songs};
use files::{FileDialog, Operation};
use std::{
    cell::RefCell,
    sync::{LazyLock, mpsc::Sender},
};

use eframe::egui::{self, Event, Key};

use crate::{
    envelope::Adsr,
    input::{
        InputConfig, InputId, InputKind, NoteRoute, RoutingError, default_inputs, default_routes,
    },
    keyboard::{KeyEvent, Keys},
    live_engine::{Instrument, LoopMonitor, LoopStatus, LoopTrack, SynthSettings},
    looper::{LoopSettings, LoopState},
    mixer::Source,
    mixer_ui::MixerUi,
    oscilloscope::Oscilloscope,
    synth::VoiceMode,
    synth_event::SynthEvent,
    waveform::Waveform,
};

static STUDIO_TITLE: LazyLock<String> =
    LazyLock::new(|| format!("{} Studio", config::APP_NAME.display));

enum TrackAction {
    Select(u8),
    Record(u8),
    Delete(u8),
    Input(u8, Option<InputId>),
    Synth(u8, u8),
}

fn loop_track_controls(
    ui: &mut egui::Ui,
    mut track: crate::live_engine::TrackStatus,
    inputs: &[InputConfig],
    synths: &[NamedSynth],
    selected: Option<u8>,
    transport: LoopState,
    actions: &mut Vec<TrackAction>,
) {
    let response = ui.vertical(|ui| {
        if ui
            .selectable_label(selected == Some(track.id), format!("Track {}", track.id))
            .clicked()
        {
            actions.push(TrackAction::Select(track.id));
        }
        let (state, color) = match track.state {
            LoopState::Recording => ("Recording", egui::Color32::from_rgb(239, 109, 104)),
            _ if track.armed => ("Armed", egui::Color32::from_rgb(223, 184, 93)),
            LoopState::Playing => ("Playing", egui::Color32::from_rgb(104, 202, 148)),
            LoopState::Stopped => ("Stopped", ui.visuals().weak_text_color()),
        };
        ui.colored_label(color, state);
        if track.is_audio {
            ui.label("WAV recording");
            if ui.button("×").on_hover_text("Delete track").clicked() {
                actions.push(TrackAction::Delete(track.id));
            }
            return;
        }
        ui.horizontal(|ui| {
            ui.small("IN").on_hover_text("Recording input source");
            let previous = track.input;
            ui.add_enabled_ui(track.state != LoopState::Recording, |ui| {
                egui::ComboBox::from_id_salt("record_input")
                    .width(110.0)
                    .selected_text(
                        inputs
                            .iter()
                            .find(|i| Some(i.id) == track.input)
                            .map_or("None", |i| i.name.as_str()),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut track.input, None, "None");
                        for input in inputs {
                            ui.selectable_value(&mut track.input, Some(input.id), &input.name);
                        }
                    });
            })
            .response
            .on_hover_text("Source of recorded note events; independent of mixer audio routing");
            if previous != track.input {
                actions.push(TrackAction::Input(track.id, track.input));
            }
        });
        ui.horizontal(|ui| {
            ui.small("SYN").on_hover_text("Playback synth");
            let previous = track.synth_id;
            egui::ComboBox::from_id_salt("track_synth")
                .width(110.0)
                .selected_text(
                    synths
                        .iter()
                        .find(|s| s.id == track.synth_id)
                        .map_or("Synth 1", |s| s.name.as_str()),
                )
                .show_ui(ui, |ui| {
                    for synth in synths {
                        ui.selectable_value(&mut track.synth_id, synth.id, &synth.name);
                    }
                });
            if previous != track.synth_id {
                actions.push(TrackAction::Synth(track.id, track.synth_id));
            }
        });
        ui.horizontal(|ui| {
            let can_record = transport != LoopState::Stopped
                && track.state != LoopState::Recording
                && !track.armed;
            if ui
                .add_enabled(
                    can_record,
                    egui::Button::new("●").fill(egui::Color32::from_rgb(107, 45, 43)),
                )
                .on_hover_text("Record: replace this track’s take on the next loop boundary")
                .clicked()
            {
                actions.push(TrackAction::Record(track.id));
            }
            if ui.button("×").on_hover_text("Delete track").clicked() {
                actions.push(TrackAction::Delete(track.id));
            }
        });
        if track.recording_full {
            ui.colored_label(ui.visuals().error_fg_color, "Recording full");
        }
        ui.separator();
    });
    if ui.input(|input| {
        input.pointer.any_click()
            && input
                .pointer
                .interact_pos()
                .is_some_and(|pos| response.response.rect.contains(pos))
    }) {
        actions.insert(0, TrackAction::Select(track.id));
    }
}

use crate::presets::InstrumentKind;
use crate::synth_ui::NamedSynth;

type SnapshotReply = Result<Box<crate::song::Song>, String>;
struct SynthTrace {
    id: u8,
    scope: Oscilloscope,
    samples: Vec<f32>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Main,
    Edit(Tab),
    Audio,
}

struct SynthApp {
    page: Page,
    editor: Editor,
    pending_edit: Option<std::sync::mpsc::Receiver<SnapshotReply>>,
    sender: Sender<SynthEvent>,
    command_error: RefCell<Option<String>>,
    audio_output: Option<crate::audio_output::AudioOutput>,
    keys: Keys,
    live_keys: bool,
    monitor: live_keys::Source,
    monitored: Option<Box<SynthSettings>>,
    show_live_keys: bool,
    live_routes_changed: bool,
    focused: bool,
    show_how_to: bool,
    file_dialog: Option<FileDialog>,
    synth_expanded: bool,
    inputs_expanded: bool,
    scope: Oscilloscope,
    scope_samples: Vec<f32>,
    loop_monitor: LoopMonitor,
    loop_status: LoopStatus,
    time_signature: engine::tempo::TimeSignature,
    tempo: engine::tempo::TempoMap,
    loop_settings: LoopSettings,
    mixer: MixerUi,
    synths: Vec<NamedSynth>,
    synth_traces: Vec<SynthTrace>,
    note_routes: Vec<NoteRoute>,
    inputs: Vec<InputConfig>,
    selected_synth: u8,
    selected_track: Option<u8>,
    mixer_path: String,
    confirm_new: bool,
    project_path: String,
    song_choices: Option<Result<Vec<String>, String>>,
    project_message: String,
    project_error: bool,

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
            command_error: RefCell::new(None),
            audio_output: None,
            page: Page::Main,
            editor: Editor::default(),
            pending_edit: None,
            keys: Keys::default(),
            live_keys: true,
            monitor: live_keys::Source::Mixer,
            monitored: None,
            show_live_keys: false,
            live_routes_changed: false,
            focused: true,
            show_how_to: false,
            file_dialog: None,
            synth_expanded: false,
            inputs_expanded: false,
            scope_samples: vec![0.0; scope.sample_count()],
            scope,
            loop_monitor: LoopMonitor::default(),
            loop_status: LoopStatus::default(),
            time_signature: Default::default(),
            tempo: Default::default(),
            loop_settings: LoopSettings::default(),
            mixer: MixerUi::new(2),
            synths: vec![NamedSynth {
                id: 1,
                name: "Synth 1".into(),
                kind: InstrumentKind::Keys,
                drum_map: Vec::new(),
                settings: SynthSettings {
                    amplitude: crate::config::LIVE_NOTE_AMPLITUDE,
                    filter: Default::default(),
                    body_resonance: 0,
                    formants: None,
                    phrase: None,
                    oscillators: waveform.into(),
                    octave_shift: 0,
                    mode: voice_mode,
                    env,
                },
            }],
            synth_traces: Vec::new(),
            note_routes: default_routes(1),
            inputs: default_inputs(),
            selected_synth: 1,
            selected_track: None,
            mixer_path: mixers::default_path("default"),
            confirm_new: false,
            project_path: songs::default_path("recording"),
            song_choices: None,
            project_message: String::new(),
            project_error: false,

            pending_load: None,
        }
    }

    fn send_event(&self, event: SynthEvent) {
        if self.sender.send(event).is_err() {
            *self.command_error.borrow_mut() =
                Some("Audio engine disconnected; the requested change was not applied.".into());
        }
    }

    fn poll_project(&mut self) {
        self.mixer.poll();
        if let Some(rx) = &self.pending_edit {
            let reply = match rx.try_recv() {
                Ok(reply) => Some(reply),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Err("Audio disconnected".into())),
            };
            if let Some(reply) = reply {
                self.pending_edit = None;
                match reply {
                    Ok(song) => {
                        if let Page::Edit(tab) = self.page
                            && let Err(error) = self.editor.open_session(
                                *song,
                                &self.synths,
                                self.selected_track,
                                tab,
                            )
                        {
                            self.page = Page::Main;
                            self.project_error = true;
                            self.project_message = error;
                        } else {
                            self.project_message.clear();
                            if let Page::Edit(tab) = self.page
                                && self.loop_monitor.read().state == LoopState::Playing
                            {
                                self.editor.play(
                                    tab,
                                    self.audio_output.as_ref(),
                                    self.loop_status.sample_rate,
                                );
                            }
                        }
                    }
                    Err(e) => {
                        self.page = Page::Main;
                        self.project_error = true;
                        self.project_message = e;
                    }
                }
            }
        }

        if let Some(receiver) = &self.pending_load {
            match receiver.try_recv() {
                Ok(old_engine) => {
                    drop(old_engine);
                    self.pending_load = None;
                    self.project_error = false;
                    let count = self.loop_monitor.read_tracks().len();
                    self.project_message =
                        format!("Loaded {count} track{}.", if count == 1 { "" } else { "s" });
                    self.file_dialog = None;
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
    fn snapshot(&self) -> Result<std::sync::mpsc::Receiver<SnapshotReply>, String> {
        use crate::song::{Song, SongTrack};
        let project = Box::new(Song {
            version: config::PROJECT_FORMAT_VERSION,
            note_routes: Some(self.note_routes.clone()),
            inputs: Some(self.inputs.clone()),
            sample_rate: self.loop_status.sample_rate,
            settings: self.loop_settings,
            time_signature: self.time_signature,
            tempo_changes: self.tempo.changes().to_vec(),
            click_enabled: self.loop_status.click_enabled,
            click_solo: self.loop_status.click_solo,
            selected_instrument: self.selected_synth,
            instruments: self
                .synths
                .iter()
                .map(NamedSynth::project_instrument)
                .collect(),
            tracks: self
                .loop_monitor
                .read_tracks()
                .iter()
                .map(|t| SongTrack {
                    audio: None,
                    id: t.id,
                    instrument_id: t.synth_id,
                    role: None,
                    requires_polyphony: false,
                    assignment_priority: 0,
                    input: t.input,
                    muted: t.muted,
                    solo: t.solo,
                    volume: t.volume,
                    events: Vec::with_capacity(config::RECORDING_CAPACITY),
                })
                .collect(),
        });
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        self.sender
            .send(SynthEvent::Snapshot(project, sender))
            .map_err(|_| "Audio disconnected".to_string())?;
        Ok(receiver)
    }

    fn start(&mut self, startup: Option<(String, crate::song::Song)>) -> Result<(), String> {
        self.loop_status = self.loop_monitor.read();
        if let Some((path, song)) = startup {
            self.editor.initialize_character();
            self.install_project(song.clone(), None)?;
            self.editor.open(song, &self.synths, None)?;
            self.project_path = path;
        }
        self.open_tab(Tab::Character)
    }
    fn open_tab(&mut self, tab: Tab) -> Result<(), String> {
        if self.editor.draft.is_none() {
            self.pending_edit = Some(self.snapshot()?);
        }
        self.editor.enter(tab);
        self.page = Page::Edit(tab);
        Ok(())
    }
    fn return_to_mixer(&mut self, apply: bool) -> Result<(), String> {
        if apply && let Some(draft) = self.editor.draft.as_ref() {
            let mut song = draft.song.clone();
            if self.live_routes_changed {
                self.keep_live_routes(&mut song);
            }
            let patches = self.editor.mixer_overrides();
            self.install_project(song, Some(&patches))?;
        }
        if apply {
            self.editor.flush_recovery();
        }
        if let Some(output) = &self.audio_output {
            output.return_to_mixer();
        }
        self.editor.draft = None;
        self.editor.dirty = false;
        self.page = Page::Main;
        Ok(())
    }
    fn load_project(&mut self, path: &str) -> Result<(), String> {
        let song = songs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let resume_mixer = self.loop_status.state == LoopState::Playing;
        self.install_project(song.clone(), None)?;
        if resume_mixer {
            self.send_event(SynthEvent::PlayLoop(self.loop_settings));
        }
        self.editor.open(song, &self.synths, None)?;
        self.editor.follow_song_change(
            matches!(self.page, Page::Edit(Tab::Band)),
            self.audio_output.as_ref(),
            self.loop_status.sample_rate,
        );
        match self.page {
            Page::Edit(tab) => self.editor.enter(tab),
            Page::Main => self.editor.draft = None,
            Page::Audio => unreachable!("Audio settings have no file actions"),
        }
        self.confirm_new = false;
        self.project_path = path.to_owned();
        Ok(())
    }

    fn install_project(
        &mut self,
        project: crate::song::Song,
        patches: Option<&[(u8, SynthSettings)]>,
    ) -> Result<(), String> {
        project.validate()?;
        let channels = self.loop_status.output_channels;
        let mut mixer_config = self.mixer.config.clone();
        let prepared_output = if let Some(output) = self
            .audio_output
            .as_mut()
            .filter(|output| !output.choices().is_empty())
        {
            if patches.is_none() {
                output.refresh_routes(&mut mixer_config)?;
            }
            let prepared = output.prepare(&mixer_config)?;
            if patches.is_none() {
                output.configure_project(&mixer_config)?;
            }
            Some(prepared)
        } else {
            mixer_config.validate(channels)?;
            None
        };
        let set = self.editor.instruments();
        let mut replacement = project.prepare_studio(
            None,
            self.loop_status.sample_rate,
            self.loop_monitor.clone(),
            Some(set),
        )?;
        for &(id, settings) in patches.unwrap_or_default() {
            replacement.edit_synth(id, settings);
        }
        let channels = if let Some((mixer, channels)) = prepared_output {
            replacement.set_output_mixer(channels, mixer);
            channels
        } else {
            replacement.configure_outputs(channels, mixer_config.clone())?;
            channels
        };
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        self.sender
            .send(SynthEvent::ReplaceEngine(replacement, sender))
            .map_err(|_| "Audio disconnected".to_string())?;
        self.selected_track = None;
        self.loop_monitor.replace_tracks(&project);
        self.time_signature = project.time_signature;
        self.tempo = engine::tempo::TempoMap::new(&project.tempo_changes);
        self.loop_settings = project.settings;
        self.selected_synth = project.selected_instrument;
        self.live_routes_changed = false;
        self.note_routes = project.resolved_note_routes();
        self.inputs = project.resolved_inputs();
        self.synths = project
            .instruments
            .into_iter()
            .map(|i| {
                let mut s = NamedSynth::from(i);
                s.settings = set.sound(
                    s.kind,
                    engine::instrument_type::TrackRole::for_instrument(s.kind),
                );
                s
            })
            .collect();
        self.editor.remember_mixer_defaults(&self.synths);
        for &(id, settings) in patches.unwrap_or_default() {
            if let Some(synth) = self.synths.iter_mut().find(|s| s.id == id) {
                synth.settings = settings;
            }
        }
        self.synth_traces.clear();
        self.mixer.load(mixer_config, channels);
        self.pending_load = Some(receiver);
        self.project_error = false;
        self.project_message = "Loading…".into();
        Ok(())
    }
    fn load_mixer_profile(&mut self, path: &str) -> Result<(), String> {
        let mut mixer = mixers::read(path)?;
        let channels = if let Some(output) = &mut self.audio_output {
            output.refresh_routes(&mut mixer)?;
            output.configure_project(&mixer)?
        } else {
            let channels = self.loop_status.output_channels;
            let prepared = crate::mixer::Mixer::prepare_at_rate(
                mixer.clone(),
                channels,
                self.loop_status.sample_rate,
            )?;
            self.mixer.send_mixer(prepared, &self.sender)?;
            channels
        };
        self.mixer.load(mixer, channels);
        Ok(())
    }

    fn selected_settings(&self) -> SynthSettings {
        self.synths
            .iter()
            .find(|s| s.id == self.selected_synth)
            .expect("selected synth exists")
            .settings
    }

    fn selected_settings_mut(&mut self) -> &mut SynthSettings {
        &mut self
            .synths
            .iter_mut()
            .find(|s| s.id == self.selected_synth)
            .expect("selected synth exists")
            .settings
    }

    fn select_synth(&mut self, id: u8) {
        if self.selected_synth == id {
            return;
        }
        self.selected_track = None;
        if !self.synths.iter().any(|synth| synth.id == id) {
            return;
        }
        self.selected_synth = id;
        self.send_event(SynthEvent::SelectSynth(id));
    }

    fn add_synth(&mut self) {
        let Some(id) = (1..=u8::MAX).find(|id| !self.synths.iter().any(|s| s.id == *id)) else {
            self.project_error = true;
            self.project_message = "Cannot add synth: all 255 synth IDs are in use.".into();
            return;
        };
        let selected = self
            .synths
            .iter()
            .find(|s| s.id == self.selected_synth)
            .expect("selected synth exists");
        let settings = selected.settings;
        let kind = selected.kind;
        let mut instrument = Instrument::new(id, settings);
        self.loop_monitor
            .attach_scope(&mut instrument, self.loop_status.sample_rate);
        self.synths.push(NamedSynth {
            id,
            name: format!("Synth {id}"),
            kind,
            drum_map: Vec::new(),
            settings,
        });
        self.send_event(SynthEvent::AddSynth(instrument));
        self.mixer.reset_source(Source::Synth(id));
        self.select_synth(id);
    }

    fn set_note_route(&mut self, input: InputId, synth_id: u8, enabled: bool) {
        let exists = self
            .note_routes
            .iter()
            .any(|r| r.input == input && r.synth_id == synth_id);
        if enabled
            && !exists
            && self.note_routes.iter().filter(|r| r.input == input).count()
                >= config::MAX_SYNTHS_PER_INPUT
        {
            self.project_error = true;
            self.project_message = RoutingError::ConnectionLimit.message();
            return;
        }
        self.project_error = false;
        self.project_message.clear();
        self.note_routes
            .retain(|r| !(r.input == input && r.synth_id == synth_id));
        if enabled {
            self.note_routes.push(NoteRoute { input, synth_id });
        }
        self.send_event(SynthEvent::NoteRoute {
            input,
            synth_id,
            enabled,
        });
    }
    fn add_input(&mut self) {
        let Some(id) = (1..=config::MAX_INPUTS as u8)
            .map(InputId)
            .find(|id| !self.inputs.iter().any(|input| input.id == *id))
        else {
            self.project_error = true;
            self.project_message = RoutingError::InputLimit.message();
            return;
        };
        self.project_error = false;
        self.project_message.clear();
        self.inputs.push(InputConfig {
            id,
            name: format!("Input {}", id.0),
            kind: InputKind::UpperKeys,
        });
        self.send_event(SynthEvent::ConfigureInput {
            id,
            kind: InputKind::UpperKeys,
        });
    }
    fn remove_input(&mut self, id: InputId) {
        self.project_error = false;
        self.project_message.clear();
        self.inputs.retain(|input| input.id != id);
        self.note_routes.retain(|route| route.input != id);
        self.send_event(SynthEvent::RemoveInput(id));
    }
    fn input_controls(&mut self, ui: &mut egui::Ui) {
        egui::Frame::group(ui.style())
            .fill(egui::Color32::from_rgb(28, 33, 40))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .button(if self.inputs_expanded {
                            "▼ Inputs"
                        } else {
                            "▶ Inputs"
                        })
                        .clicked()
                    {
                        self.inputs_expanded = !self.inputs_expanded;
                    }
                    ui.weak(format!("{} / {}", self.inputs.len(), config::MAX_INPUTS));
                    if self.inputs_expanded && ui.button("Add input").clicked() {
                        self.add_input();
                    }
                });
                if !self.inputs_expanded {
                    ui.horizontal_wrapped(|ui| {
                        for input in &self.inputs {
                            ui.weak(format!("{} · {}", input.name, input.kind.name()));
                        }
                    });
                    return;
                }
                self.input_routes(ui);
            });
    }
    fn synth_cards(&mut self, ui: &mut egui::Ui) {
        if ui.button("Add synth").clicked() {
            self.add_synth();
        }
        if ui.available_width() > 800. {
            ui.weak("Keys 1–7 change the first oscillator on the selected card.");
        }
        let mut select = None;
        let mut edits = Vec::new();
        let scopes = self.loop_monitor.read_scopes();
        for synth in &self.synths {
            if !self.synth_traces.iter().any(|trace| trace.id == synth.id) {
                let scope = scopes
                    .iter()
                    .find(|(id, _)| *id == synth.id)
                    .map(|(_, scope)| scope.clone())
                    .unwrap_or_else(|| Oscilloscope::new(self.loop_status.sample_rate));
                self.synth_traces.push(SynthTrace {
                    id: synth.id,
                    samples: vec![0.0; scope.sample_count()],
                    scope,
                });
            }
        }
        egui::ScrollArea::horizontal()
            .id_salt("synth_cards_scroll")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for synth in &mut self.synths {
                        let trace = self
                            .synth_traces
                            .iter_mut()
                            .find(|trace| trace.id == synth.id)
                            .unwrap();
                        trace.scope.snapshot(&mut trace.samples);
                        let before = synth.settings;
                        ui.push_id(("synth_card", synth.id), |ui| {
                            if crate::synth_ui::card(
                                ui,
                                synth,
                                &self.inputs,
                                &self.note_routes,
                                synth.id == self.selected_synth,
                                &trace.samples,
                                self.audio_output.as_ref().map(|out| &out.layers),
                            ) {
                                select = Some(synth.id);
                            }
                        });
                        if before != synth.settings {
                            edits.push((synth.id, synth.settings));
                        }
                    }
                });
            });
        for (id, settings) in edits {
            self.send_event(SynthEvent::EditSynth {
                id,
                settings: Box::new(settings),
            });
        }
        if let Some(id) = select {
            self.select_synth(id);
        }
    }

    #[cfg(test)]
    fn apply_preset(&mut self, preset: SynthPreset) {
        self.apply_settings(preset.settings);
    }

    #[cfg(test)]
    fn apply_settings(&mut self, settings: SynthSettings) {
        if self.selected_settings() != settings {
            *self.selected_settings_mut() = settings;
            self.send_event(SynthEvent::EditSynth {
                id: self.selected_synth,
                settings: Box::new(settings),
            });
        }
    }

    #[cfg(test)]
    fn set_octave_shift(&mut self, shift: i8) {
        self.apply_settings(SynthSettings {
            octave_shift: shift.clamp(config::MIN_OCTAVE_SHIFT, config::MAX_OCTAVE_SHIFT),
            ..self.selected_settings()
        });
    }

    #[cfg(test)]
    fn set_voice_mode(&mut self, mode: VoiceMode) {
        self.apply_settings(SynthSettings {
            mode,
            ..self.selected_settings()
        });
    }

    fn set_waveform(&mut self, waveform: Waveform) {
        let settings = self.selected_settings_mut();
        if settings.oscillators.first_waveform() != waveform {
            settings.oscillators.set_first_waveform(waveform);
            self.send_event(SynthEvent::SetWaveform(waveform));
        }
    }

    #[cfg(test)]
    fn set_envelope(&mut self, env: Adsr) {
        self.apply_settings(SynthSettings {
            env,
            ..self.selected_settings()
        });
    }

    fn play_loop(&mut self) {
        if self.loop_status.state == LoopState::Stopped && self.loop_settings.is_valid() {
            Editor::stop(self.audio_output.as_ref());
            self.send_event(SynthEvent::PlayLoop(self.loop_settings));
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
            self.send_event(SynthEvent::ArmTrack(id));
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
        let settings = self.selected_settings();
        let mut track = LoopTrack::new(
            id,
            settings.oscillators,
            settings.mode,
            settings.env,
            self.loop_status.sample_rate,
        );
        track.synth_id = self.selected_synth;
        track.input = self
            .note_routes
            .iter()
            .find(|r| r.synth_id == self.selected_synth)
            .map(|r| r.input)
            .or_else(|| self.inputs.first().map(|input| input.id));
        self.loop_monitor.register_track(id);
        self.loop_monitor.assign_synth(id, self.selected_synth);
        self.send_event(SynthEvent::AddTrack(track));
        self.mixer.reset_source(Source::Track(id));
    }

    fn loop_controls(&mut self, ui: &mut egui::Ui) {
        let stopped = self.loop_status.state == LoopState::Stopped;
        ui.horizontal(|ui| {
            ui.label(if self.tempo.changes().is_empty() {
                "BPM"
            } else {
                "Initial BPM"
            });
            if ui
                .add(
                    egui::DragValue::new(&mut self.loop_settings.bpm)
                        .range(config::MIN_BPM..=config::MAX_BPM)
                        .speed(0.1)
                        .max_decimals(1),
                )
                .changed()
            {
                self.send_event(SynthEvent::SetBpm(self.loop_settings.bpm));
            }
            ui.add_enabled_ui(stopped, |ui| {
                ui.label("Beats");
                ui.add(
                    egui::DragValue::new(&mut self.loop_settings.beats).range(
                        self.tempo
                            .changes()
                            .last()
                            .map_or(config::MIN_LOOP_BEATS, |c| c.position_beats as u32 + 1)
                            ..=config::MAX_LOOP_BEATS,
                    ),
                );
            });
        });
        ui.weak("Play starts the click. Record replaces only that track’s take.");
        if ui.button("Add track").clicked() {
            self.add_track();
        }
    }

    fn route_key(&self, event: KeyEvent) {
        if self.monitored.is_some()
            && let Some(out) = &self.audio_output
        {
            out.monitor_key(event);
            return;
        }
        for input in &self.inputs {
            let command = match event {
                KeyEvent::On { kind, id, pitch } if input.kind == kind => Some(SynthEvent::On {
                    input: input.id,
                    id,
                    pitch,
                }),
                KeyEvent::Off { kind, id } if input.kind == kind => Some(SynthEvent::Off {
                    input: input.id,
                    id,
                }),
                _ => None,
            };
            if let Some(command) = command {
                self.send_event(command);
            }
        }
    }

    fn release_all(&mut self) {
        if self.monitored.is_some() {
            for event in self.keys.presses() {
                if let KeyEvent::On { kind, id, .. } = event {
                    self.route_key(KeyEvent::Off { kind, id });
                }
            }
        }
        self.keys.clear();
        self.send_event(SynthEvent::AllOff);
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
                        if self.page == Page::Main && !self.show_live_keys && key == Key::Escape {
                            self.release_all();
                            return true;
                        }
                        if self.page == Page::Main
                            && !self.show_live_keys
                            && let Some((_, waveform)) = crate::synth_ui::WAVEFORM_SHORTCUTS
                                .into_iter()
                                .find(|(shortcut, _)| *shortcut == key)
                        {
                            self.set_waveform(waveform);
                            continue;
                        }
                    }
                    if *pressed && !self.live_keys {
                        continue;
                    }
                    if let Some(event) =
                        self.keys
                            .handle(key, *pressed, *repeat, modifiers.shift, modifiers.ctrl)
                    {
                        self.route_key(event);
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
        let project_was_open = self.file_dialog.is_some();
        self.poll_project();
        if let Some(output) = &mut self.audio_output {
            output.poll_health();
        }
        if project_was_open && self.file_dialog.is_none() {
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
        let popup_was_open = egui::Popup::is_any_open(ctx);
        let live_modal_open = self.show_live_keys;
        let captured_before = self.page == Page::Audio
            || self.show_how_to
            || self.file_dialog.is_some()
            || ctx.wants_keyboard_input()
            || (popup_was_open && !live_modal_open);
        self.loop_status = self.loop_monitor.read();

        if !popup_was_open
            && !self.show_how_to
            && !self.show_live_keys
            && !project_was_open
            && !ctx.wants_keyboard_input()
            && self.page != Page::Audio
            && self.pending_edit.is_none()
            && self.pending_load.is_none()
        {
            for (key, op) in [(Key::S, Operation::Save), (Key::O, Operation::Load)] {
                if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, key)) {
                    self.open_files(op);
                }
            }
        }
        self.scope.snapshot(&mut self.scope_samples);
        ctx.request_repaint_after(std::time::Duration::from_millis(
            config::UI_REPAINT_INTERVAL_MS,
        ));

        egui::TopBottomPanel::top("app_header").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if self.page == Page::Audio && ui.button("← Back to synth").clicked() {
                    self.page = Page::Main;
                }
                ui.heading(STUDIO_TITLE.as_str());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(self.pending_edit.is_none(), |ui| {
                        ui.menu_button("☰", |ui| {
                            if ui
                                .add_enabled(
                                    self.editor.draft.is_none(),
                                    egui::Button::new("Audio settings & health"),
                                )
                                .clicked()
                            {
                                self.page = Page::Audio;
                                ui.close();
                            }

                            if ui.button("How to").clicked() {
                                self.file_dialog = None;
                                self.show_how_to = true;
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text("Menu")
                    });
                    if self.page != Page::Audio {
                        let ready = self.pending_edit.is_none() && self.pending_load.is_none();
                        for operation in [Operation::Load, Operation::Save] {
                            if ui
                                .add_enabled(ready, egui::Button::new(operation.label()))
                                .clicked()
                            {
                                self.open_files(operation);
                            }
                        }
                        ui.add_enabled_ui(ready, |ui| {
                            self.live_controls(ui);
                            self.song_picker(ui);
                        });
                    }
                });
            });
        });
        if self.loop_status.voice_limit_reached {
            egui::TopBottomPanel::top("voice_limit_warning").show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(ui.visuals().error_fg_color,
                        format!("Voice limit reached ({} per synth/track); earlier notes were replaced.", config::LIVE_VOICES));
                    if ui.small_button("Dismiss").clicked() { self.send_event(SynthEvent::ClearVoiceWarning); }
                });
            });
        }
        if self.page != Page::Audio {
            egui::TopBottomPanel::top("studio_transport").show(ctx, |ui| {
                ui.add_enabled_ui(
                    self.pending_load.is_none() && self.pending_edit.is_none(),
                    |ui| {
                        self.transport(ui);
                    },
                );
            });
            egui::TopBottomPanel::top("studio_tabs").show(ctx, |ui| {
                let busy = self.pending_load.is_some() || self.pending_edit.is_some();
                let editable =
                    self.loop_status.state != LoopState::Recording && !self.loop_status.armed;
                let mut result = Ok(());
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let home = self.page == Page::Edit(Tab::Character);
                        if ui
                            .add_enabled(
                                editable,
                                egui::Button::selectable(
                                    home,
                                    egui::RichText::new("Character Designer")
                                        .strong()
                                        .color(egui::Color32::from_rgb(96, 210, 182)),
                                ),
                            )
                            .on_disabled_hover_text("Finish recording or disarm tracks to edit")
                            .clicked()
                            && !home
                        {
                            result = self.open_tab(Tab::Character);
                        }
                        if !home {
                            ui.strong(self.editor.character_name());
                        }
                        if let Page::Edit(tab) = self.page
                            && !home
                        {
                            ui.weak("›");
                            ui.strong(tab.title());
                            if self.editor.character_changed()
                                && ui.small_button("Save character…").clicked()
                            {
                                self.open_page_files(Operation::Save, Page::Edit(Tab::Character));
                            }
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.weak("Instruments");
                        for tab in Tab::TOOLS {
                            if tab == Tab::Song {
                                ui.separator();
                                ui.weak("Audition");
                            }
                            let selected = self.page == Page::Edit(tab);
                            if ui
                                .add_enabled(
                                    editable,
                                    egui::Button::selectable(selected, tab.title()),
                                )
                                .on_disabled_hover_text("Finish recording or disarm tracks to edit")
                                .clicked()
                                && !selected
                            {
                                result = self.open_tab(tab);
                            }
                        }
                        if ui
                            .selectable_label(self.page == Page::Main, "Mixer")
                            .on_hover_text("Play this character in the mixer")
                            .clicked()
                            && self.page != Page::Main
                        {
                            result = self.return_to_mixer(true);
                        }
                    });
                    if self.editor.draft.is_some()
                        && matches!(self.page,Page::Edit(tab) if self.editor.edits_session(tab))
                    {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Apply to mixer").clicked() {
                                result = self.return_to_mixer(true);
                            }
                            if ui
                                .add_enabled(self.editor.dirty, egui::Button::new("Discard edits"))
                                .clicked()
                            {
                                result = self.return_to_mixer(false);
                            }
                            if self.page == Page::Edit(Tab::Song) {
                                if ui.button("New song").clicked() {
                                    self.confirm_new = true;
                                }
                                if self.confirm_new {
                                    if ui.button("Start blank song").clicked() {
                                        self.editor.new_song(self.loop_status.sample_rate);
                                        self.editor.follow_song_change(
                                            false,
                                            self.audio_output.as_ref(),
                                            self.loop_status.sample_rate,
                                        );
                                        self.project_path = songs::default_path("untitled");
                                        self.confirm_new = false;
                                    }
                                    if ui.button("Cancel").clicked() {
                                        self.confirm_new = false;
                                    }
                                }
                            } else {
                                ui.weak("Session edits only");
                            }
                        });
                    }
                });
                if let Err(e) = result {
                    self.project_error = true;
                    self.project_message = e;
                }
            });
        }
        let status = self.loop_status;
        let show_status = !self.project_message.is_empty()
            || self.command_error.borrow().is_some()
            || status.audio_error.is_some()
            || status.routing_error.is_some()
            || status.input_note_limit_reached
            || status.output_clipped
            || status.recording_limit_reached;
        if show_status {
            egui::TopBottomPanel::bottom("operation_status").show(ctx,|ui| {
                if !self.project_message.is_empty() {ui.colored_label(if self.project_error {ui.visuals().error_fg_color}else{ui.visuals().text_color()},&self.project_message);}
                let color=ui.visuals().error_fg_color;
                if let Some(error) = self.command_error.borrow().as_deref() {
                    ui.colored_label(color, error);
                }
                if let Some(error) = status.audio_error {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(color, error.message());
                        if ui.small_button("Dismiss audio error").clicked() {
                            self.send_event(SynthEvent::ClearAudioError);
                        }
                    });
                }
                if let Some(error)=status.routing_error {ui.colored_label(color,error.message());}
                if status.input_note_limit_reached {ui.colored_label(color,format!("Held-input note limit reached ({}); some presses were ignored.",config::MAX_HELD_INPUT_NOTES));}
                if status.recording_limit_reached {ui.colored_label(color,format!("Recording limit reached ({} events); a track omitted some presses. Start a new take to clear.",config::MAX_RECORDED_EVENTS));}
                if status.output_clipped {ui.colored_label(color,"Output clipping: reduce mixer levels and reset peaks.");}
            });
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            if self.pending_load.is_some() {ui.disable();}
            let restored = if let Page::Edit(tab) = self.page {self.editor.header(ui,tab,self.audio_output.as_ref(),self.loop_status.sample_rate)}else{false};
            if self.editor.take_recovered(){self.project_path=songs::default_path("recovered");}
            egui::ScrollArea::vertical()
                .id_salt(match self.page { Page::Audio => "audio_page", Page::Main=>"main_controls",Page::Edit(t)=>t.title() })
                .show(ui, |ui| {
                    if self.pending_load.is_some() {
                        ui.disable();
                    }
                    if let Page::Edit(tab)=self.page {
                        self.editor.show(ui,tab,self.audio_output.as_ref(),self.loop_status.sample_rate, restored);
                        if let Some(next)=self.editor.navigate.take(){self.editor.enter(next);self.page=Page::Edit(next);}
                        if matches!(tab,Tab::Sound|Tab::Drums|Tab::Character|Tab::Band) {
                            ui.separator();
                            ui.weak("Live preview");
                            crate::scope_ui::ScopeView::new(config::SCOPE_DISPLAY_GAIN,70.).show(ui,&self.scope_samples);
                        }
                        return;
                    }
                    if self.page == Page::Audio {
                        ui.heading("Audio settings & health");
                        ui.weak("Playback continues while you configure outputs and inspect diagnostics.");
                        if let Some(output) = &mut self.audio_output {
                            if let Some(channels) = output.show(ui, &mut self.mixer.config) {
                                self.mixer.load(self.mixer.config.clone(), channels);
                                self.loop_status = self.loop_monitor.read();
                            }
                        } else {
                            ui.label("Audio output is unavailable.");
                        }
                        return;
                    }
                    if let Some(output) = &mut self.audio_output {
                        output.show_alerts(ui);
                    }
                    self.input_controls(ui);
                    ui.add_space(5.0);
                    egui::Frame::group(ui.style())
                        .fill(egui::Color32::from_rgb(34, 31, 28))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let label = if self.synth_expanded {
                                    "▼ Synths"
                                } else {
                                    "▶ Synths"
                                };
                                if ui.button(label).clicked() {
                                    self.synth_expanded = !self.synth_expanded;
                                }
                                if !self.synth_expanded {
                                    let mut selected = self.selected_synth;
                                    for synth in &self.synths {
                                        ui.selectable_value(&mut selected, synth.id, &synth.name);
                                    }
                                    self.select_synth(selected);
                                }
                            });
                            if self.synth_expanded {
                                self.synth_cards(ui);
                            }
                        });
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.weak(format!(
                            "Live output · {} ms · {}× display gain",
                            self.scope.window_ms(),
                            config::SCOPE_DISPLAY_GAIN
                        ));
                    });
                    crate::scope_ui::ScopeView::default().show(ui, &self.scope_samples);
                    ui.add_space(12.0);
                    egui::Frame::group(ui.style())
                        .fill(egui::Color32::from_rgb(29, 35, 32))
                        .show(ui, |ui| self.loop_controls(ui));
                    if let Some(output) = &self.audio_output {
                        self.mixer
                            .set_devices(output.choices(), output.default_id());
                    }
                    let mixer_tracks = self.loop_monitor.read_tracks();
                    let mut sources: Vec<_> = mixer_tracks
                        .iter()
                        .map(|t| (Source::Track(t.id), format!("Track {}", t.id)))
                        .collect();
                    sources.extend(
                        self.synths
                            .iter()
                            .map(|s| (Source::Synth(s.id), format!("Live: {}", s.name))),
                    );
                    sources.push((Source::Click, "Click".into()));
                    let mut actions = Vec::new();
                    let selected_track = self.selected_track;
                    let inputs = &self.inputs;
                    let synths = &self.synths;
                    self.mixer.draw_with_track_controls(
                        ui,
                        &self.loop_status,
                        &sources,
                        &mixer_tracks,
                        &self.sender,
                        |ui, id| {
                            if let Some(track) = mixer_tracks.iter().find(|track| track.id == id) {
                                loop_track_controls(
                                    ui,
                                    *track,
                                    inputs,
                                    synths,
                                    selected_track,
                                    self.loop_status.state,
                                    &mut actions,
                                );
                            }
                        },
                    );
                    if let Some(output) = &mut self.audio_output
                        && let Some(channels) = output.sync(&self.mixer.config)
                    {
                        self.loop_status = self.loop_monitor.read();
                        self.mixer.load(self.mixer.config.clone(), channels);
                    }
                    for action in actions {
                        match action {
                            TrackAction::Select(id) => self.select_track(id),
                            TrackAction::Record(id) => self.arm_track(id),
                            TrackAction::Delete(id) => {
                                if self.selected_track == Some(id) {
                                    self.selected_track = None;
                                }
                                self.loop_monitor.remove_track(id);
                                self.send_event(SynthEvent::DeleteTrack(id));
                            }
                            TrackAction::Input(id, input) => {
                                self.send_event(SynthEvent::TrackInput { id, input });
                            }
                            TrackAction::Synth(id, synth_id) => {
                                self.loop_monitor.assign_synth(id, synth_id);
                                if self.selected_track == Some(id) {
                                    self.select_synth(synth_id);
                                    self.selected_track = Some(id);
                                }
                                self.send_event(SynthEvent::TrackSynth { id, synth_id });
                            }
                        }
                    }
                });
        });

        if let Some(output) = &self.audio_output {
            output.layers.finish_pass(ctx.cumulative_pass_nr());
        }
        let modal_was_open = self.show_how_to || self.file_dialog.is_some();
        if self.show_live_keys {
            self.live_modal(ctx);
        }
        self.file_modal(ctx);

        if self.show_how_to {
            let modal = egui::Modal::new(egui::Id::new("how_to")).show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.heading("Play with your keyboard");
                ui.add_space(8.0);
                ui.monospace("Black keys    W  E     T  Y  U     O  P");
                ui.monospace("White keys   A  S  D  F  G  H  J  K  L  ;  '");
                ui.label("Shift: octave up. Control: octave down. Hold multiple keys for chords.");
                ui.label("Lower Keys: Z X C V B N M , . / play C D E F G A B C D E. Both inputs use Shift/Control for octave changes.");
                ui.label("Toggle Live to play on any editor tab. Open Keys to connect keyboard rows to mixer synths. Track selection only changes what you edit. Keys 1–7 change oscillator 1’s waveform.");
                ui.label("Escape closes this help. On the audio settings page, Escape returns to the synth. On the main page, outside menus and help, Escape exits the app.");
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

        if self.page == Page::Audio
            && !modal_was_open
            && !popup_was_open
            && !egui::Popup::is_any_open(ctx)
            && events.iter().any(|event| {
                matches!(
                    event,
                    Event::Key {
                        key: Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            })
        {
            self.page = Page::Main;
        }
        let captured = self.page == Page::Audio
            || modal_was_open
            || captured_before
            || ctx.wants_keyboard_input()
            || (!self.show_live_keys && egui::Popup::is_any_open(ctx))
            || (live_modal_open && !self.show_live_keys);
        self.sync_monitor();
        let previous = self.selected_settings().oscillators.first_waveform();
        let held_before = self.keys.held_count();
        let close = self.handle_input(&events, focused, captured);
        if previous != self.selected_settings().oscillators.first_waveform()
            || held_before != self.keys.held_count()
        {
            ctx.request_repaint();
        }
        if closing || close {
            self.release_all();
            self.editor.flush_recovery();
            self.send_event(SynthEvent::Shutdown);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for SynthApp {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.update_ui(ctx);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.save_preferences();
        self.release_all();
        self.send_event(SynthEvent::Shutdown);
    }
}

pub(crate) fn run(
    sender: Sender<SynthEvent>,
    waveform: Waveform,
    voice_mode: VoiceMode,
    scope: Oscilloscope,
    env: Adsr,
    audio: (LoopMonitor, crate::audio_output::AudioOutput),
    (startup, band): (
        Option<(String, crate::song::Song)>,
        Option<engine::storage::bands::Lineup>,
    ),
) {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1080.0, 840.0])
            .with_min_inner_size([620.0, 780.0]),
        ..Default::default()
    };
    eframe::run_native(
        STUDIO_TITLE.as_str(),
        options,
        Box::new(move |cc| {
            crate::theme::install(&cc.egui_ctx);
            let mut app = SynthApp::new(sender, waveform, voice_mode, scope, env);
            app.loop_monitor = audio.0;
            app.audio_output = Some(audio.1);
            app.editor.enable_recovery();
            let startup = app.restore_preferences(startup);
            if let Err(error) = app.start(startup).and_then(|()| {
                if let Some(lineup) = band {
                    app.editor.set_band(lineup);
                    app.open_tab(Tab::Band)?;
                }
                Ok(())
            }) {
                app.project_error = true;
                app.project_message = error;
            }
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
    fn oscillator_actions_stay_on_the_right_at_different_editor_widths() {
        let mut patch = InstrumentKind::Piano.preset().settings;
        patch.oscillators.active_mut()[0].key_track_db_per_octave = 0.;
        patch.oscillators.active_mut()[1].waveform = Waveform::FilteredNoise;
        let mut monitor = crate::synth_ui::LayerMonitor::default();
        let scopes = crate::layer_scopes::LayerScopes::default();
        for width in [480., 600., 960., 1240., 1440.] {
            let ctx = egui::Context::default();
            let mut draw = || {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 700.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            crate::synth_ui::oscillators(
                                ui,
                                &mut patch,
                                Some(&mut monitor),
                                Some(&scopes),
                                None,
                            );
                        });
                    },
                )
            };
            draw();
            let frame = draw();
            let wave = text_position(&frame, "Sine");
            let paths = frame
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Path(path) if path.points.len() > 100 => Some(path),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert!(paths.len() >= 2);
            assert_eq!(paths[0].points[0].x, paths[1].points[0].x);
            assert!(paths[0].points.last().unwrap().x - paths[0].points[0].x >= 200.);
            assert_ne!(paths[0].stroke.color, paths[1].stroke.color);
            let first = text_position(&frame, "76.0%");
            if width >= 900. {
                let second = text_position(&frame, "14.0%");
                assert!((first.x - second.x).abs() < 1.);
                assert!(second.y > first.y);
            }
            let solo = text_position(&frame, "S");
            let mute = text_position(&frame, "M");
            let remove = text_position(&frame, "×");
            assert!(wave.x < solo.x && solo.x < mute.x && mute.x < remove.x);
            assert!((wave.y - solo.y).abs() < 3. && (wave.y - mute.y).abs() < 3.);
            assert!(
                (width - 100. ..width).contains(&solo.x) && remove.x < width,
                "{width} {solo:?} {remove:?}"
            );
            let tuning = text_position(&frame, "0.00 Hz");
            let tracking = text_position(&frame, "Key tracking");
            assert!(tracking.x < width);
            for (label, value) in [
                ("Level", first),
                ("Offset", tuning),
                ("Key tracking", text_position(&frame, "0.0 dB/oct")),
            ] {
                let caption = text_position(&frame, label);
                assert!(caption.y < value.y);
                assert!(
                    (caption.x - value.x).abs() < 2.,
                    "{width} {label} {caption:?} {value:?}"
                );
            }
            for label in ["AMPLITUDE", "DYNAMICS", "TUNING"] {
                text_position(&frame, label);
            }
        }
    }

    #[test]
    fn compact_cards_expand_independently_and_keep_monitor_controls() {
        let ctx = egui::Context::default();
        let scopes = crate::layer_scopes::LayerScopes::default();
        let mut monitor = crate::synth_ui::LayerMonitor::default();
        let original = InstrumentKind::Piano.preset().settings;
        let mut patch = original;
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960., 960.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        crate::synth_ui::oscillators(
                            ui,
                            &mut patch,
                            Some(&mut monitor),
                            Some(&scopes),
                            None,
                        );
                    });
                },
            )
        };
        let mut press = |label: &str| {
            draw(vec![]);
            let frame = draw(vec![]);
            let pos = text_position(&frame, label);
            let button = |pressed| Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            draw(vec![Event::PointerMoved(pos)]);
            draw(vec![button(true)]);
            draw(vec![button(false)]);
            draw(vec![])
        };

        let compact = press("Compact");
        text_position(&compact, "▶ 4");
        text_position(&compact, "76.0%");
        assert!(
            !compact
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text=="TUNING"))
        );
        assert!(
            compact
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Path(path) if path.points.len()>100))
        );
        let expanded = press("▶ 2");
        text_position(&expanded, "▶ 1");
        text_position(&expanded, "▼ 2");
        text_position(&expanded, "▶ 3");
        text_position(&expanded, "TUNING");
        let solo = press("S");
        assert!(solo.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.color == egui::Color32::from_rgb(248,192,102))));
        press("M");
        let muted = press("▶ 1");
        text_position(&muted, "▼ 1");
        text_position(&muted, "▼ 2");
        press("Clear S/M");
        press("▼ 1");
        let removed = press("×");
        text_position(&removed, "▼ 1");
        text_position(&removed, "▶ 2");
        text_position(&removed, "14.0%");
        let tuning = press("Harmonic stretch");
        for label in ["Bass · C2", "Middle · C4", "Treble · C6"] {
            text_position(&tuning, label);
        }
        press("Reset to zero");
        press("Harmonic stretch");
        let strings = press("String count");
        text_position(&strings, "C2 (36)");
        text_position(&strings, "C3 (48)");
        press("Vary string count by pitch");
        let mut expected = original;
        expected.oscillators.mix.string_count = None;
        expected.oscillators.mix.harmonic_stretch = Default::default();
        expected.oscillators.remove(0).unwrap();
        assert_eq!(expected, patch);
        assert!(!monitor.active());
    }

    #[test]
    fn dragging_the_level_edits_only_one_oscillator() {
        let ctx = egui::Context::default();
        let mut patch = InstrumentKind::Piano.preset().settings;
        let mut expected = patch;
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960., 700.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        crate::synth_ui::oscillators(ui, &mut patch, None, None, None);
                    });
                },
            )
        };
        draw(vec![]);
        let start = text_position(&draw(vec![]), "76.0%");
        let end = start + egui::vec2(25., 0.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        draw(vec![Event::PointerMoved(start)]);
        draw(vec![button(start, true)]);
        draw(vec![Event::PointerMoved(end)]);
        draw(vec![button(end, false)]);
        let level = patch.oscillators.active()[0].level;
        assert!(level > expected.oscillators.active()[0].level);
        expected.oscillators.active_mut()[0].level = level;
        assert_eq!(patch, expected);
    }

    #[test]
    fn collapsed_piano_shows_only_its_waveform_count() {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let mut patch = InstrumentKind::Piano.preset().settings;
        let scopes = crate::layer_scopes::LayerScopes::default();
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        crate::synth_ui::oscillators(ui, &mut patch, None, Some(&scopes), None);
                    });
                    scopes.finish_pass(ctx.cumulative_pass_nr());
                },
            )
        };
        draw(vec![]);
        assert!(scopes.capture().is_some());
        let pos = text_position(&draw(vec![]), "Oscillators");
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        draw(vec![Event::PointerMoved(pos), button(true)]);
        draw(vec![button(false)]);
        let frame = draw(vec![]);
        text_position(&frame, "12 × Sine · 1 × Filtered noise");
        assert!(scopes.capture().is_none());
        assert!(!frame.shapes.iter().any(
            |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == "+ Oscillator")
        ));
    }

    #[test]
    fn oscillator_controls_stop_at_capacity_and_can_remove_the_first_layer() {
        let (sender, _receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        let ctx = egui::Context::default();
        let press = |app: &mut SynthApp, label: &str| {
            draw(app, &ctx, vec![]);
            let output = draw(app, &ctx, vec![]);
            click(app, &ctx, text_position(&output, label));
        };
        for count in 2..=config::MAX_OSCILLATORS {
            press(&mut app, "+ Oscillator");
            assert_eq!(app.selected_settings().oscillators.active().len(), count);
        }
        let full = app.selected_settings().oscillators;
        press(&mut app, "+ Oscillator");
        assert_eq!(app.selected_settings().oscillators, full);
        press(&mut app, "×");
        assert_eq!(
            app.selected_settings().oscillators.active(),
            &full.active()[1..]
        );
        press(&mut app, "+ Oscillator");
        assert_eq!(
            app.selected_settings().oscillators.active().len(),
            config::MAX_OSCILLATORS
        );
    }

    #[test]
    fn choosing_a_sound_changes_only_the_selected_role() {
        let (sender, _rx) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(44100),
            Adsr::default(),
        );
        app.editor
            .open(songs::get("fur_elise").unwrap(), &app.synths, None)
            .unwrap();
        app.open_tab(Tab::Character).unwrap();
        app.editor
            .load_item(Tab::Character, "Linnet", None)
            .unwrap();
        let ctx = egui::Context::default();
        let mut press = |label: &str| {
            draw(&mut app, &ctx, vec![]);
            let frame = draw(&mut app, &ctx, vec![]);
            click(&mut app, &ctx, text_position(&frame, label));
            app.editor.instruments()
        };
        let original = press("Acoustic piano");
        let updated = press("Chiptune");
        assert_eq!(updated.lead.name(), "Chiptune");
        assert_eq!(updated.lead.settings().mode, original.lead.settings().mode);
        assert_eq!(updated.chordal, original.chordal);
        assert_eq!(updated.bass, original.bass);
        assert_eq!(updated.drums, original.drums);
    }

    #[test]
    fn header_switches_songs_in_place_and_confirms_pending_edits() {
        let (sender, rx) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(44100),
            Adsr::default(),
        );
        let mut engine = crate::live_engine::LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            44100,
            app.loop_monitor.clone(),
        );
        let mut pump = |app: &mut SynthApp| {
            for event in rx.try_iter() {
                engine.handle(event);
            }
            engine.publish_status();
            app.poll_project();
        };
        app.start(Some((
            songs::default_path("fur_elise"),
            songs::get("fur_elise").unwrap(),
        )))
        .unwrap();
        pump(&mut app);
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let press = |app: &mut SynthApp, label: &str| {
            draw(app, &ctx, vec![]);
            let pos = text_position(&draw(app, &ctx, vec![]), label);
            draw(app, &ctx, vec![Event::PointerMoved(pos)]);
            click(app, &ctx, pos);
        };
        press(&mut app, "Edit Lead");
        press(&mut app, "+ Oscillator");
        assert!(app.editor.character_changed());
        let character = app.editor.instruments();
        press(&mut app, "Song · fur_elise");
        press(&mut app, "hey_jude");
        assert!(app.pending_load.is_some(), "{}", app.project_message);
        pump(&mut app);
        assert!(app.page == Page::Edit(Tab::Sound));
        assert_eq!(app.editor.instruments(), character);
        assert_eq!(app.project_path, songs::default_path("hey_jude"));
        assert_eq!(app.loop_settings, songs::get("hey_jude").unwrap().settings);
        app.editor.dirty = true;
        press(&mut app, "Song · hey_jude");
        press(&mut app, "dammit");
        press(&mut app, "Cancel");
        assert!(app.file_dialog.is_none() && app.pending_load.is_none());
        assert_eq!(app.project_path, songs::default_path("hey_jude"));
        app.return_to_mixer(false).unwrap();
        press(&mut app, "Song · hey_jude");
        press(&mut app, "dammit");
        press(&mut app, "Switch song");
        pump(&mut app);
        assert!(app.page == Page::Main && app.editor.draft.is_none());
        assert_eq!(app.project_path, songs::default_path("dammit"));
    }

    #[test]
    fn startup_opens_the_named_song_on_the_character_and_drills_into_its_sounds() {
        let (sender, rx) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(44100),
            Adsr::default(),
        );
        let song = songs::get("fur_elise").unwrap();
        let path = songs::default_path("fur_elise");
        app.start(Some((path.clone(), song.clone()))).unwrap();
        let mut engine = crate::live_engine::LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            44100,
            app.loop_monitor.clone(),
        );
        for command in rx.try_iter() {
            engine.handle(command);
        }
        engine.publish_status();
        app.poll_project();
        assert_eq!(app.project_path, path);
        assert!(app.page == Page::Edit(Tab::Character));
        assert!(app.loop_monitor.read().state == LoopState::Stopped);
        let ctx = egui::Context::default();
        let press = |app: &mut SynthApp, label: &str| {
            draw(app, &ctx, vec![]);
            let frame = draw(app, &ctx, vec![]);
            let pos = text_position(&frame, label);
            // Move before pressing so a jump between rows isn't a drag on the scroll area.
            draw(app, &ctx, vec![Event::PointerMoved(pos)]);
            click(app, &ctx, pos);
        };
        press(&mut app, "Edit Bass");
        assert!(app.page == Page::Edit(Tab::Sound));
        let original = app.editor.instruments();
        assert_eq!(
            original,
            engine::storage::characters::get("Nightingale")
                .unwrap()
                .instruments
        );
        press(&mut app, "S");
        press(&mut app, "Clear S/M");
        press(&mut app, "M");
        press(&mut app, "Clear S/M");
        assert_eq!(app.editor.instruments(), original);
        press(&mut app, "+ Oscillator");
        let edited = app.editor.instruments().bass.patch.unwrap();
        let previous = original.sound(
            InstrumentKind::Bass,
            engine::instrument_type::TrackRole::Bass,
        );
        assert_eq!(
            edited.oscillators.active().len(),
            previous.oscillators.active().len() + 1
        );
        press(&mut app, "Undo");
        assert_eq!(app.editor.instruments().bass, original.bass);
        press(&mut app, "Redo");
        press(&mut app, "Low-pass");
        assert_ne!(app.editor.instruments().bass, original.bass);
        assert_eq!(app.editor.instruments().lead, original.lead);
        press(&mut app, "Character Designer");
        press(&mut app, "Edit kit");
        assert!(app.page == Page::Edit(Tab::Drums));
        press(&mut app, "Character Designer");
        press(&mut app, "Edit song");
        assert!(app.page == Page::Edit(Tab::Song));
        assert!(app.editor.draft.as_ref().unwrap().song == song);
        assert!(!app.editor.song_changed());
    }
    #[test]
    fn audio_page_opens_from_menu_blocks_notes_and_returns_by_back_or_escape() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(8000),
            Adsr::default(),
        );
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "☰"));
        let output = draw(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            text_position(&output, "Audio settings & health"),
        );
        assert!(app.page == Page::Audio);
        assert!(receiver.try_recv().is_err());
        let output = draw(&mut app, &ctx, vec![key(Key::A, true)]);
        text_position(&output, "Audio output is unavailable.");
        assert!(receiver.try_recv().is_err());
        click(&mut app, &ctx, text_position(&output, "← Back to synth"));
        assert!(app.page == Page::Main);
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "▶ Synths");
        app.page = Page::Audio;
        draw(&mut app, &ctx, vec![key(Key::Escape, true)]);
        assert!(app.page == Page::Main);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn input_and_synth_panels_start_collapsed_and_expand_independently() {
        let (sender, _receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(8000),
            Adsr::default(),
        );
        assert!(!app.inputs_expanded && !app.synth_expanded);
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "▶ Inputs"));
        assert!(app.inputs_expanded && !app.synth_expanded);
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Add input");
        click(&mut app, &ctx, text_position(&output, "▶ Synths"));
        assert!(app.inputs_expanded && app.synth_expanded);
    }

    #[test]
    fn voice_warning_survives_focus_release_and_is_visible_until_dismissed() {
        let (sender, receiver) = mpsc::channel();
        let monitor = LoopMonitor::default();
        let mut engine = crate::live_engine::LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            8000,
            monitor.clone(),
        );
        for id in 0..=config::LIVE_VOICES as u8 {
            engine.handle(SynthEvent::On {
                input: InputId(1),
                id,
                pitch: 60 + id,
            });
        }
        engine.handle(SynthEvent::AllOff);
        engine.publish_status();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(8000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        app.inputs_expanded = true;
        app.loop_monitor = monitor;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        let label = format!(
            "Voice limit reached ({} per synth/track); earlier notes were replaced.",
            config::LIVE_VOICES
        );
        assert!(text_position(&output, &label).y < 120.0);
        click(&mut app, &ctx, text_position(&output, "Dismiss"));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::ClearVoiceWarning
        ));
        engine.handle(SynthEvent::ClearVoiceWarning);
        engine.publish_status();
        assert!(!app.loop_monitor.read().voice_limit_reached);
    }

    #[test]
    fn editing_an_unselected_card_targets_only_that_synth() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        app.inputs_expanded = true;
        app.add_synth();
        app.select_synth(1);
        while receiver.try_recv().is_ok() {}
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        let second_waveform = output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == "Sine" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        click(&mut app, &ctx, second_waveform);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Square"));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::EditSynth {
                id: 2,
                settings
            } if settings.oscillators.first_waveform()==Waveform::Square
        ));
        assert_eq!(app.selected_synth, 1);
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::Sine
        );
        assert_eq!(
            app.synths[0].settings.oscillators.first_waveform(),
            Waveform::Sine
        );
        assert_eq!(
            app.synths[1].settings.oscillators.first_waveform(),
            Waveform::Square
        );
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn tracks_never_reference_a_removed_default_input() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        app.inputs_expanded = true;
        app.remove_input(InputId(1));
        app.add_track();
        let mut added = None;
        while let Ok(event) = receiver.try_recv() {
            if let SynthEvent::AddTrack(track) = event {
                added = Some(track);
            }
        }
        assert!(added.unwrap().input.is_none());
    }

    #[test]
    fn configured_keyboard_inputs_can_share_a_mapping_and_limits_are_explicit() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        app.inputs_expanded = true;
        assert_eq!(app.inputs, default_inputs());
        app.add_input();
        while receiver.try_recv().is_ok() {}
        app.handle_input(&[key(Key::A, true)], true, false);
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::On {
                input: InputId(1),
                id: 60,
                ..
            }
        ));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::On {
                input: InputId(2),
                id: 60,
                ..
            }
        ));
        app.handle_input(&[key(Key::A, false)], true, false);
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::Off {
                input: InputId(1),
                id: 60
            }
        ));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::Off {
                input: InputId(2),
                id: 60
            }
        ));
        while app.inputs.len() < config::MAX_INPUTS {
            app.add_input();
        }
        while receiver.try_recv().is_ok() {}
        app.add_input();
        assert!(app.project_error);
        assert!(receiver.try_recv().is_err());
        assert!(
            app.project_message
                .contains(&config::MAX_INPUTS.to_string())
        );
        for _ in 1..=config::MAX_SYNTHS_PER_INPUT {
            app.add_synth();
        }
        while receiver.try_recv().is_ok() {}
        for id in 2..=config::MAX_SYNTHS_PER_INPUT as u8 {
            app.set_note_route(InputId(1), id, true);
        }
        while receiver.try_recv().is_ok() {}
        app.set_note_route(InputId(1), config::MAX_SYNTHS_PER_INPUT as u8 + 1, true);
        assert!(app.project_error);
        assert!(receiver.try_recv().is_err());
        assert_eq!(
            app.note_routes
                .iter()
                .filter(|r| r.input == InputId(1))
                .count(),
            config::MAX_SYNTHS_PER_INPUT
        );
    }

    #[test]
    fn input_cards_route_to_synths_and_tracks_choose_configured_inputs() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        app.inputs_expanded = true;
        app.add_synth();
        while receiver.try_recv().is_ok() {}
        app.synth_expanded = false;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            row_text_position(&output, "To synths", "Synth 2"),
        );
        assert!(app.note_routes.contains(&NoteRoute {
            input: crate::input::DEFAULT_INPUT_ID,
            synth_id: 2
        }));
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::NoteRoute {
                input: crate::input::DEFAULT_INPUT_ID,
                synth_id: 2,
                enabled: true
            }
        ));
        app.add_input();
        receiver.try_recv().unwrap();
        app.inputs[1].kind = InputKind::LowerKeys;
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        // Track input selector uses names, so same-type inputs remain distinguishable.
        let selector = row_text_position(&output, "IN", "Input 1");
        click(&mut app, &ctx, selector);
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::SelectSynth(1)
        ));
        assert_eq!(app.selected_track, Some(1));
        let output = draw(&mut app, &ctx, vec![]);
        let choice = output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == "Input 2" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        click(&mut app, &ctx, choice);
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::TrackInput {
                id: 1,
                input: Some(InputId(2))
            }
        ));
    }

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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        let settings = app.synths[0].settings;
        app.synths = (1..=u8::MAX)
            .map(|id| NamedSynth {
                id,
                name: format!("Synth {id}"),
                kind: InstrumentKind::Keys,
                drum_map: Vec::new(),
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
    fn duplicated_tracks_have_independent_names_types_and_roles() {
        use engine::instrument_type::TrackRole;
        let (sender, _rx) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(44100),
            Adsr::default(),
        );
        let song = songs::get("fur_elise").unwrap();
        app.editor.open(song.clone(), &app.synths, None).unwrap();
        app.editor.load_item(Tab::Character, "Robin", None).unwrap();
        app.open_tab(Tab::Song).unwrap();
        for width in [620., 1080.] {
            let ctx = egui::Context::default();
            let mut layout = || {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 780.),
                        )),
                        ..Default::default()
                    },
                    |ctx| app.update_ui(ctx),
                )
            };
            layout();
            let frame = layout();
            let volume = text_position(&frame, "Volume");
            let track = text_position(&frame, "Track");
            if width > 1000. {
                assert!(volume.x > width / 2.);
                assert!((volume.y - track.y).abs() < 6.);
                text_position(&frame, "Band priority");
            } else {
                assert!(volume.y > text_position(&frame, "Keep overlapping notes").y);
            }
            text_position(&frame, "1/16");
        }
        let original = app.editor.instruments();
        let ctx = egui::Context::default();
        let press = |app: &mut SynthApp, label: &str| {
            draw(app, &ctx, vec![]);
            let frame = draw(app, &ctx, vec![]);
            click(app, &ctx, text_position(&frame, label));
        };
        press(&mut app, "Bass");
        let frame = draw(&mut app, &ctx, vec![]);
        text_position(&frame, "Mellow bass");
        text_position(&frame, "· Monophonic");
        press(&mut app, "Keep overlapping notes");
        text_position(&draw(&mut app, &ctx, vec![]), "· Polyphonic");
        press(&mut app, "Band priority");
        // Let the centered modal settle before locating its drag handles.
        for _ in 0..6 {
            draw(&mut app, &ctx, vec![]);
        }
        let frame = draw(&mut app, &ctx, vec![]);
        let from = text_position(&frame, "☰   1 · Melody I");
        let to = text_position(&frame, "☰   2 · Melody II") - egui::vec2(0., 5.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        draw(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(from), button(from, true)],
        );
        draw(&mut app, &ctx, vec![Event::PointerMoved(to)]);
        draw(&mut app, &ctx, vec![button(to, false)]);
        let ranked = &app.editor.draft.as_ref().unwrap().song.tracks;
        assert_eq!(ranked[0].id, 1);
        assert_eq!(ranked[0].assignment_priority, 3);
        assert_eq!(ranked[1].assignment_priority, 2);
        press(&mut app, "Done");
        press(&mut app, "…");
        press(&mut app, "Duplicate track");
        press(&mut app, "Piano");
        press(&mut app, "Guitar");
        press(&mut app, "Auto · Chords");
        assert_eq!(app.editor.draft.as_ref().unwrap().song.tracks[1].role, None);
        press(&mut app, "Chords");
        let edited = &app.editor.draft.as_ref().unwrap().song;
        let tracks = &edited.tracks;
        assert_eq!(tracks.len(), song.tracks.len() + 1);
        assert_eq!(tracks[0].role, Some(TrackRole::Bass));
        assert!(tracks[0].requires_polyphony);
        assert_ne!(tracks[0].instrument_id, tracks[1].instrument_id);
        assert_eq!(tracks[1].role, Some(TrackRole::Chordal));
        assert!(tracks[1].events == song.tracks[0].events);
        let source = edited.track_instrument(tracks[0].id).unwrap();
        let copy = edited.track_instrument(tracks[1].id).unwrap();
        assert_eq!(source.name, "Melody I");
        assert_eq!(source.kind, InstrumentKind::Piano);
        assert_eq!(copy.name, "Melody I copy");
        assert_eq!(copy.kind, InstrumentKind::Guitar);
        edited.validate().unwrap();
        assert_eq!(app.editor.instruments(), original);
        let edited = edited.clone();
        for _ in 0..4 {
            press(&mut app, "Undo");
        }
        let restored = &app.editor.draft.as_ref().unwrap().song;
        assert_eq!(restored.tracks.len(), song.tracks.len());
        assert_eq!(restored.instruments.len(), song.instruments.len());
        for _ in 0..4 {
            press(&mut app, "Redo");
        }
        assert!(app.editor.draft.as_ref().unwrap().song == edited);
    }

    #[test]
    fn studio_edits_a_note_undoes_and_applies_changes_through_the_tabs() {
        let (sender, rx) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(44100),
            Adsr::default(),
        );
        let mut engine = crate::live_engine::LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            44100,
            app.loop_monitor.clone(),
        );
        let ctx = egui::Context::default();
        let pump = |engine: &mut crate::live_engine::LiveEngine| {
            for command in rx.try_iter() {
                engine.handle(command);
            }
            engine.publish_status();
        };
        pump(&mut engine);
        let press = |app: &mut SynthApp, label: &str| {
            draw(app, &ctx, vec![]);
            let frame = draw(app, &ctx, vec![]);
            click(app, &ctx, text_position(&frame, label));
        };
        press(&mut app, "Song Editor");
        pump(&mut engine);
        draw(&mut app, &ctx, vec![]);
        let frame = draw(&mut app, &ctx, vec![]);
        let pos = text_position(&frame, "C4 · 60");
        click(&mut app, &ctx, pos + egui::vec2(70., 0.));
        assert_eq!(
            app.editor.draft.as_ref().unwrap().song.tracks[0]
                .events
                .len(),
            2
        );
        press(&mut app, "Undo");
        assert!(
            app.editor.draft.as_ref().unwrap().song.tracks[0]
                .events
                .is_empty()
        );
        press(&mut app, "Redo");
        press(&mut app, "Drum Kit Editor");
        press(&mut app, "+ Drum track");
        press(&mut app, "Sound Designer");
        press(&mut app, "Mixer synth");
        press(&mut app, "▶ Track");
        // The headless app has no device, but the track prepared successfully.
        text_position(&draw(&mut app, &ctx, vec![]), "Audio output unavailable");
        press(&mut app, "Low-pass");
        press(&mut app, "Band Simulator");
        press(&mut app, "+ Player");
        let frame = draw(&mut app, &ctx, vec![]);
        text_position(&frame, "Player 2");
        let file = std::env::temp_dir().join(format!("studio-draft-{}.json", std::process::id()));
        app.project_path = file.to_str().unwrap().into();
        press(&mut app, "Edit character");
        assert!(app.page == Page::Edit(Tab::Character));
        press(&mut app, "Use on Player 1");
        assert!(app.page == Page::Edit(Tab::Band));
        for (tab, kind) in [
            ("Character Designer", "character"),
            ("Band Simulator", "band"),
            ("Drum Kit Editor", "drum kit"),
            ("Sound Designer", "sound"),
            ("Song Editor", "song"),
        ] {
            press(&mut app, tab);
            for op in ["Load", "Save"] {
                press(&mut app, op);
                let frame = draw(&mut app, &ctx, vec![]);
                if op == "Save" && kind == "sound" {
                    text_position(&frame, "Save new sound");
                    press(&mut app, "Replace an existing sound…");
                    press(&mut app, "Chiptune");
                    text_position(&draw(&mut app, &ctx, vec![]), "Replace sound");
                } else {
                    text_position(&frame, &format!("{op} {kind}"));
                }
                assert!(!frame.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.job.text.contains("mixer profile"))));
                press(&mut app, "Cancel");
                assert!(app.file_dialog.is_none());
            }
        }
        press(&mut app, "Save");
        press(&mut app, "Save song");
        assert!(app.file_dialog.is_none());
        assert!(!app.project_error, "{}", app.project_message);
        let saved = songs::read(&app.project_path).unwrap();
        assert!(saved == app.editor.draft.as_ref().unwrap().song);
        std::fs::remove_file(file).unwrap();
        press(&mut app, "Apply to mixer");
        pump(&mut engine);
        app.poll_project();
        assert!(app.page == Page::Main);
        assert_eq!(app.synths.len(), 2);
        assert_eq!(
            app.synths[0].settings.filter,
            crate::synth::ToneFilter::LowPass(1500.)
        );
        let snapshot = app.snapshot().unwrap();
        pump(&mut engine);
        let song = snapshot.recv().unwrap().unwrap();
        song.validate().unwrap();
        assert_eq!(song.tracks[0].events.len(), 2);
        assert_eq!(song.instruments[1].drum_map.len(), 4);
        app.open_tab(Tab::Character).unwrap();
        pump(&mut engine);
        app.poll_project();
        let overrides = app.editor.mixer_overrides();
        assert!(overrides.contains(&(app.synths[0].id, app.synths[0].settings)));
        assert!(!app.editor.song_changed());
    }
    #[test]
    fn studio_preserves_assignment_priorities_when_resaving_a_song() {
        let saved = mixer_round_trip("fur_elise");
        let priorities: Vec<_> = saved
            .tracks
            .iter()
            .map(|t| (t.id, t.assignment_priority))
            .collect();
        assert_eq!(priorities, [(1, 2), (2, 3), (3, 0), (4, 0), (5, 0), (6, 1)]);
    }

    #[test]
    fn mixer_snapshot_preserves_the_vocal_and_tempo_map() {
        let saved = mixer_round_trip("twinkle");
        let original = songs::get("twinkle").unwrap();
        assert_eq!(saved.tracks[0].audio, original.tracks[0].audio);
        assert_eq!(saved.tempo_changes, original.tempo_changes);
    }

    fn mixer_round_trip(id: &str) -> crate::song::Song {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        let mut engine = crate::live_engine::LiveEngine::new(
            Waveform::Sine,
            VoiceMode::Polyphonic,
            48000,
            app.loop_monitor.clone(),
        );
        engine.publish_status();
        app.loop_status = app.loop_monitor.read();
        app.project_path = songs::default_path(id);
        app.load_project(&app.project_path.clone()).unwrap();
        engine.handle(receiver.try_recv().unwrap());
        engine.publish_status();
        app.poll_project();
        let path = std::env::temp_dir().join(format!(
            "{}-{id}-{}.json",
            crate::config::APP_NAME.slug,
            std::process::id()
        ));
        app.project_path = path.to_str().unwrap().into();
        let snapshot = app.snapshot().unwrap();
        engine.handle(receiver.try_recv().unwrap());
        songs::write(&app.project_path, &snapshot.recv().unwrap().unwrap()).unwrap();
        assert!(!app.project_error, "{}", app.project_message);
        let saved = songs::read(&app.project_path).unwrap();
        std::fs::remove_file(path).unwrap();
        saved
    }

    #[test]
    fn loading_from_the_modal_updates_tracks_closes_help_and_reports_success() {
        let path = std::env::temp_dir().join(format!(
            "{}-ui-load-{}.json",
            crate::config::APP_NAME.slug,
            std::process::id()
        ));
        let project = serde_json::json!({
            "version":1,"sample_rate":48000,"settings":{"bpm":160.0,"beats":16},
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        app.loop_monitor = monitor;
        app.project_path = path.to_str().unwrap().into();
        app.page = Page::Edit(Tab::Song);
        app.open_files(Operation::Load);

        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Load song"));
        assert!(app.pending_load.is_some());
        while let Ok(event) = receiver.try_recv() {
            engine.handle(event);
        }
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        assert!(app.file_dialog.is_none());
        assert_eq!(app.selected_synth, 7);
        assert_eq!(
            app.loop_settings,
            LoopSettings {
                bpm: 160.0,
                beats: 16
            }
        );
        assert_eq!(app.loop_monitor.read_tracks()[0].id, 9);
        text_position(&output, "Loaded 1 track.");
        app.play_loop();
        while let Ok(event) = receiver.try_recv() {
            engine.handle(event);
        }
        assert!((0..100).any(|_| engine.next_frame(&mut [0.0; 2]) != 0.0));
        app.open_files(Operation::Load);
        std::fs::remove_file(&path).unwrap();
        // A missing file must leave the loaded session intact and show its error.
        app.loop_status.state = LoopState::Stopped;
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Load song"));
        assert!(app.file_dialog.is_some());
        assert!(app.project_message.starts_with("Load failed:"));
        assert_eq!(app.selected_synth, 7);
    }

    #[test]
    fn mixer_save_opens_only_profile_save_and_escape_closes_it() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        app.inputs_expanded = true;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        assert!(
            !output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.job.text=="Song file"))
        );
        text_position(&output, "Load");
        click(&mut app, &ctx, text_position(&output, "Save"));

        assert!(app.file_dialog.is_some());
        assert!(receiver.try_recv().is_err());
        let output = draw(&mut app, &ctx, vec![key(Key::A, true)]);
        text_position(&output, "Save mixer profile");
        assert!(!output.shapes.iter().any(|s|matches!(&s.shape, egui::Shape::Text(t) if matches!(t.galley.job.text.as_str(),"Load mixer profile"|"Save song"))));

        assert_eq!(app.project_path, songs::default_path("recording"));
        assert!(receiver.try_recv().is_err());
        draw(&mut app, &ctx, vec![key(Key::Escape, true)]);
        assert!(app.file_dialog.is_none());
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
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
        assert!(!output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.job.text=="Waveform" || t.galley.job.text=="Envelope")));
        click(
            &mut app,
            &ctx,
            row_text_position(&output, "▶ Synths", "Triangle sound"),
        );
        assert_eq!(app.selected_synth, 2);
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::Triangle
        );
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
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::Triangle
        );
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "☰"));
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "How to"));
        assert!(app.show_how_to);
        assert!(receiver.try_recv().is_err());
        let output = draw(&mut app, &ctx, vec![key(Key::A, true)]);
        text_position(&output, "Play with your keyboard");
        assert!(receiver.try_recv().is_err());
        draw(&mut app, &ctx, vec![key(Key::Escape, true)]);
        assert!(!app.show_how_to);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn clicking_track_selects_its_sound() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        app.inputs_expanded = true;
        app.add_synth();
        app.set_waveform(Waveform::Triangle);
        app.add_track();
        app.select_synth(1);
        while receiver.try_recv().is_ok() {}
        app.synth_expanded = false;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Track 2"));
        assert_eq!(app.selected_track, Some(2));
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::Triangle
        );
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::SelectSynth(2)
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Sine keys"));
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Kick"));
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::Kick
        );
        assert_eq!(app.selected_settings().octave_shift, 0);
        assert_eq!(app.selected_settings().env.sustain_level(), 0.0);
        assert!(
            matches!(receiver.try_recv(), Ok(SynthEvent::EditSynth {settings,..}) if settings.oscillators.first_waveform() == Waveform::Kick)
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        let bass = synth_presets()
            .into_iter()
            .find(|preset| preset.name == "Bass")
            .unwrap();
        let default_shift = bass.settings.octave_shift;
        let custom_shift = if default_shift != -3 { -3 } else { 2 };
        app.apply_preset(bass);
        assert_eq!(app.selected_settings().octave_shift, default_shift);
        assert!(
            matches!(receiver.try_recv(), Ok(SynthEvent::EditSynth{settings,..}) if settings.octave_shift == default_shift)
        );
        app.add_synth();
        assert_eq!(app.selected_settings().octave_shift, default_shift);
        assert!(matches!(receiver.try_recv(), Ok(SynthEvent::AddSynth(_))));
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::SelectSynth(2))
        ));
        app.set_octave_shift(custom_shift);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::EditSynth{settings,..}) if settings.octave_shift == custom_shift
        ));
        app.select_synth(1);
        assert_eq!(app.selected_settings().octave_shift, default_shift);
        app.select_synth(2);
        assert_eq!(app.selected_settings().octave_shift, custom_shift);
        let ctx = egui::Context::default();
        collapse_oscillators(&mut app, &ctx);
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Octave shift");
        text_position(&output, "Custom");
    }

    #[test]
    fn changing_the_live_sound_preserves_the_saved_vocal_role() {
        let (sender, _receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(
            &mut app,
            &ctx,
            text_position(&output, "Instrument · Sine keys"),
        );
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Ooh voice"));
        let voice = InstrumentKind::OohVoice.preset();
        assert_eq!(app.selected_settings(), voice.settings);
        app.apply_preset(InstrumentKind::Guitar.preset());
        let saved = app.synths[0].project_instrument();
        assert_eq!(saved.kind, InstrumentKind::OohVoice);
        assert_eq!(NamedSynth::from(saved).settings, voice.settings);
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Sine keys"));
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Snare"));
        let event = receiver
            .try_recv()
            .expect("Preset should send its complete settings");
        let SynthEvent::EditSynth { settings, .. } = event else {
            panic!("Expected one atomic settings update");
        };
        assert_eq!(settings.oscillators.first_waveform(), Waveform::WhiteNoise);
        assert_eq!(settings.env.sustain_level(), 0.0);
        assert_eq!(app.selected_settings().env, settings.env);
        assert_eq!(app.synths[0].settings, *settings);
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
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
        app.synth_expanded = false;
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
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::Sine
        );
        engine.handle(receiver.try_recv().unwrap());
        app.select_synth(2);
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::WhiteNoise
        );
        engine.handle(receiver.try_recv().unwrap());
        assert_eq!(app.synths[1].name, "Noise");
    }

    fn row_text_position(output: &egui::FullOutput, row: &str, label: &str) -> egui::Pos2 {
        let row_pos = text_position(output, row);
        let row_y = row_pos.y;
        output
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape {
                    let center = text.pos + text.galley.size() * 0.5;
                    if text.galley.job.text == label
                        && if row.starts_with("Track ") {
                            center.y >= row_y
                                && center.x >= row_pos.x - 30.0
                                && center.x < row_pos.x + 220.0
                        } else {
                            (center.y - row_y).abs() < 8.0
                        }
                    {
                        return Some(center);
                    }
                }
                None
            })
            .unwrap_or_else(|| panic!("Missing {label} in {row}"))
    }

    #[test]
    fn add_record_and_delete_preserve_existing_ids_and_reuse_deleted_ids() {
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        app.loop_monitor = monitor;
        app.synth_expanded = false;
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
        click(&mut app, &ctx, text_position(&output, "▶"));
        engine.handle(receiver.try_recv().unwrap());
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, row_text_position(&output, "Track 2", "●"));
        let event = receiver.try_recv().unwrap();
        assert!(matches!(event, SynthEvent::ArmTrack(2)));
        engine.handle(event);
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, row_text_position(&output, "Track 1", "×"));
        let event = receiver.try_recv().unwrap();
        assert!(matches!(event, SynthEvent::DeleteTrack(1)));
        engine.handle(event);
        engine.publish_status();
        let tracks = app.loop_monitor.read_tracks();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, 2);
        assert!(tracks[0].armed && !tracks[0].muted);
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
    fn follow_tracks_character_changes_while_lock_preserves_the_sound() {
        let (sender, _receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(44100),
            Adsr::default(),
        );
        app.editor
            .open(songs::get("fur_elise").unwrap(), &app.synths, None)
            .unwrap();
        app.open_tab(Tab::Character).unwrap();
        app.monitor = live_keys::Source::Follow;
        app.sync_monitor();
        let original = app.monitored.clone().unwrap();
        app.monitor = live_keys::Source::Lock;
        app.editor
            .load_item(Tab::Character, "Linnet", None)
            .unwrap();
        app.sync_monitor();
        assert_eq!(app.monitored.as_ref(), Some(&original));
        app.monitor = live_keys::Source::Follow;
        app.sync_monitor();
        assert_ne!(app.monitored.as_ref(), Some(&original));
        assert_eq!(
            app.monitored.as_deref(),
            app.editor.live_sound(Tab::Character).as_ref()
        );
        app.monitor = live_keys::Source::Mixer;
        app.sync_monitor();
        assert!(app.monitored.is_none());
    }

    #[test]
    fn live_picker_keeps_routing_and_preset_when_applying_to_mixer() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(44100),
            Adsr::default(),
        );
        app.editor
            .open(songs::get("fur_elise").unwrap(), &app.synths, None)
            .unwrap();
        app.open_tab(Tab::Character).unwrap();
        let ctx = egui::Context::default();
        app.show_live_keys = true;
        draw(&mut app, &ctx, vec![]);
        let frame = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&frame, "Add input"));
        draw(&mut app, &ctx, vec![]);
        let frame = draw(&mut app, &ctx, vec![]);
        assert_eq!(app.inputs.len(), 2);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::ConfigureInput { .. })
        ));
        click(&mut app, &ctx, text_position(&frame, "Sine keys"));
        let frame = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&frame, "Pluck"));
        let Ok(SynthEvent::EditSynth { id, settings }) = receiver.try_recv() else {
            panic!("expected preset change")
        };
        app.return_to_mixer(true).unwrap();
        assert_eq!(app.inputs.len(), 2);
        assert_eq!(
            app.synths.iter().find(|s| s.id == id).unwrap().settings,
            *settings
        );
    }

    #[test]
    fn live_keyboard_follows_editor_tabs_and_respects_toggle_and_modal() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(44100),
            Adsr::default(),
        );
        app.editor
            .open(songs::get("fur_elise").unwrap(), &app.synths, None)
            .unwrap();
        let ctx = egui::Context::default();
        for tab in [Tab::Character, Tab::Song, Tab::Sound, Tab::Drums, Tab::Band] {
            app.open_tab(tab).unwrap();
            draw(&mut app, &ctx, vec![]);
            draw(&mut app, &ctx, vec![key(Key::A, true)]);
            assert!(
                matches!(receiver.try_recv(), Ok(SynthEvent::On { pitch: 60, .. })),
                "{}",
                tab.title()
            );
            draw(&mut app, &ctx, vec![key(Key::A, false)]);
            assert!(matches!(receiver.try_recv(), Ok(SynthEvent::Off { .. })));
        }
        let frame = draw(&mut app, &ctx, vec![key(Key::A, true)]);
        assert!(matches!(receiver.try_recv(), Ok(SynthEvent::On { .. })));
        click(&mut app, &ctx, text_position(&frame, "Live"));
        assert!(matches!(receiver.try_recv(), Ok(SynthEvent::AllOff)));
        assert_eq!(app.keys.held_count(), 0);
        let frame = draw(&mut app, &ctx, vec![key(Key::A, false), key(Key::S, true)]);
        assert!(receiver.try_recv().is_err());
        click(&mut app, &ctx, text_position(&frame, "Live"));
        let frame = draw(&mut app, &ctx, vec![key(Key::A, true)]);
        assert!(matches!(receiver.try_recv(), Ok(SynthEvent::On { .. })));
        click(&mut app, &ctx, text_position(&frame, "Keys…"));
        assert!(receiver.try_recv().is_err());
        let frame = draw(&mut app, &ctx, vec![key(Key::D, true)]);
        text_position(&frame, "Live keyboard");
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On { pitch: 64, .. })
        ));
        assert_eq!(app.keys.held_count(), 2);
        draw(&mut app, &ctx, vec![key(Key::A, false)]);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::Off { id: 60, .. })
        ));
        let frame = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&frame, "Upper Keys"));
        let frame = draw(&mut app, &ctx, vec![key(Key::F, true)]);
        text_position(&frame, "Lower Keys");
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On { pitch: 65, .. })
        ));
        draw(
            &mut app,
            &ctx,
            vec![key(Key::F, false), key(Key::Escape, true)],
        );
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::Off { id: 65, .. })
        ));
        assert!(app.show_live_keys);
        let frame = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&frame, "Input 1"));
        draw(
            &mut app,
            &ctx,
            vec![key(Key::G, true), Event::Text("g".into())],
        );
        assert!(receiver.try_recv().is_err());
        assert!(app.inputs[0].name.contains('g'));
        let frame = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&frame, "Done"));
        assert!(!app.show_live_keys);
        assert!(receiver.try_recv().is_err());
        draw(&mut app, &ctx, vec![key(Key::D, false)]);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::Off { id: 64, .. })
        ));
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        let mut event = key(Key::L, true);
        if let Event::Key { modifiers, .. } = &mut event {
            modifiers.ctrl = true;
        }
        app.handle_input(&[event], true, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On {
                input: crate::input::DEFAULT_INPUT_ID,
                id: 74,
                pitch: 62
            })
        ));
        app.handle_input(&[key(Key::L, false)], true, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::Off {
                input: crate::input::DEFAULT_INPUT_ID,
                id: 74
            })
        ));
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        app.loop_monitor = monitor;
        app.synth_expanded = false;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "▶"));
        let event = receiver.try_recv().unwrap();
        assert!(matches!(&event, SynthEvent::PlayLoop(_)));
        engine.handle(event);
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        assert_eq!(app.loop_status.state, LoopState::Playing);
        click(&mut app, &ctx, text_position(&output, "●"));
        let event = receiver.try_recv().unwrap();
        assert!(matches!(&event, SynthEvent::ArmTrack(1)));
        engine.handle(event);
        engine.publish_status();
        draw(&mut app, &ctx, vec![]);
        assert!(app.loop_status.armed);
        for _ in 0..32_000 {
            engine.next_frame(&mut [0.0; 2]);
        }
        engine.publish_status();
        let output = draw(&mut app, &ctx, vec![]);
        assert_eq!(app.loop_status.state, LoopState::Recording);
        click(&mut app, &ctx, text_position(&output, "■"));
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::Triangle
        );
        app.set_waveform(Waveform::Triangle);
        assert!(receiver.try_recv().is_err());
        app.set_waveform(Waveform::Square);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::SetWaveform(Waveform::Square))
        ));
        app.handle_input(&[key(Key::Num4, true)], true, false);
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::Sawtooth
        );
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
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::FilteredNoise
        );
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        app.handle_input(&[key(Key::A, true)], true, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On {
                input: crate::input::DEFAULT_INPUT_ID,
                id: 60,
                ..
            })
        ));
        app.handle_input(
            &[key(Key::S, true), key(Key::Num4, true), key(Key::A, false)],
            true,
            true,
        );
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::Off {
                input: crate::input::DEFAULT_INPUT_ID,
                id: 60
            })
        ));
        assert!(receiver.try_recv().is_err());
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::Sine
        );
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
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
                    let center = text.pos + text.galley.rect.center().to_vec2();
                    return clipped.clip_rect.contains(center).then_some(center);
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        let selector = text_position(&output, "Sine");
        click(&mut app, &ctx, selector);
        let output = draw(&mut app, &ctx, vec![]);
        let square = text_position(&output, "Square");
        click(&mut app, &ctx, square);
        assert_eq!(
            app.selected_settings().oscillators.first_waveform(),
            Waveform::Square
        );
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::EditSynth {
                settings,..}) if settings.oscillators.first_waveform()==Waveform::Square
        ));
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Square");
        assert!(!egui::Popup::is_any_open(&ctx));
        draw(&mut app, &ctx, vec![key(Key::A, true)]);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On {
                input: crate::input::DEFAULT_INPUT_ID,
                id: 60,
                pitch: 60
            })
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
        app.synth_expanded = true;
        app.inputs_expanded = true;
        let ctx = egui::Context::default();
        {
            let mut capture = scope.try_capture().unwrap();
            for sample in [0.1, -0.1, 0.05, -0.05] {
                capture.push(sample, false);
            }
        }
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
        {
            let mut capture = scope.try_capture().unwrap();
            for sample in [0.0; 4] {
                capture.push(sample, false);
            }
        }
        let output = draw(&mut app, &ctx, vec![]);
        let points = trace(&output);
        assert!(points.iter().all(|point| point.y == points[0].y));
    }

    #[test]
    fn scope_display_has_no_stabilization_toggle_or_audio_commands() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        app.inputs_expanded = true;
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        assert!(!output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Text(text) if text.galley.job.text == "Stabilize"
        )));
        assert!(receiver.try_recv().is_err());
    }

    // Make room for the envelope in the small test viewport.
    fn collapse_oscillators(app: &mut SynthApp, ctx: &egui::Context) {
        ctx.style_mut(|s| s.animation_time = 0.);
        draw(app, ctx, vec![]);
        let output = draw(app, ctx, vec![]);
        click(app, ctx, text_position(&output, "Oscillators"));
    }

    #[test]
    fn mixer_envelope_switch_retains_the_second_decay_when_bypassed() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Polyphonic,
            Oscilloscope::new(48000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        let ctx = egui::Context::default();
        collapse_oscillators(&mut app, &ctx);
        let press = |app: &mut SynthApp, label: &str| {
            draw(app, &ctx, vec![]);
            let frame = draw(app, &ctx, vec![]);
            click(app, &ctx, text_position(&frame, label));
            let SynthEvent::EditSynth { settings, .. } = receiver.try_recv().unwrap() else {
                panic!("Expected envelope change");
            };
            assert_eq!(settings.env, app.selected_settings().env);
            settings.env
        };

        let enabled = press(&mut app, "ADDSR");
        assert!(enabled.second_decay().enabled);
        let frame = draw(&mut app, &ctx, vec![]);
        for label in ["Decay 1", "D1 level", "Decay 2"] {
            text_position(&frame, label);
        }
        let off = press(&mut app, "ADSR");
        assert!(!off.second_decay().enabled);
        text_position(&draw(&mut app, &ctx, vec![]), "Decay");
        assert_eq!(press(&mut app, "ADDSR"), enabled);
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
            app.synth_expanded = true;
            app.inputs_expanded = true;
            let ctx = egui::Context::default();
            collapse_oscillators(&mut app, &ctx);
            draw(&mut app, &ctx, vec![]);
            let output = draw(&mut app, &ctx, vec![]);
            assert_eq!(app.selected_settings().env, initial);
            assert!(receiver.try_recv().is_err());
            let label_pos = text_position(&output, label);
            // Sliders start at the panel's left edge, before their value and label.
            let slider_pos = egui::pos2(ctx.style().spacing.slider_width * 0.75, label_pos.y);
            click(&mut app, &ctx, slider_pos);
            let SynthEvent::EditSynth { settings, .. } =
                receiver.try_recv().expect("Slider should send its setting")
            else {
                panic!("Expected envelope update");
            };
            let env = settings.env;
            assert_eq!(env, app.selected_settings().env);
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
    fn voice_mode_selector_preserves_input_releases_for_other_synths() {
        let (sender, receiver) = mpsc::channel();
        let mut app = SynthApp::new(
            sender,
            Waveform::Sine,
            VoiceMode::Legato,
            Oscilloscope::new(48_000),
            Adsr::default(),
        );
        app.synth_expanded = true;
        app.inputs_expanded = true;
        app.set_voice_mode(VoiceMode::Legato);
        assert!(receiver.try_recv().is_err());
        app.handle_input(&[key(Key::A, true)], true, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On {
                input: crate::input::DEFAULT_INPUT_ID,
                id: 60,
                ..
            })
        ));
        let ctx = egui::Context::default();
        draw(&mut app, &ctx, vec![]);
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Legato"));
        let output = draw(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, text_position(&output, "Monophonic"));
        assert_eq!(app.selected_settings().mode, VoiceMode::Monophonic);
        assert_eq!(app.keys.held_count(), 1);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::EditSynth { settings, .. }) if settings.mode == VoiceMode::Monophonic
        ));
        let output = draw(&mut app, &ctx, vec![]);
        text_position(&output, "Monophonic");
        // Releases still reach any other synths sharing this input.
        app.handle_input(&[key(Key::A, false)], true, false);
        assert!(matches!(receiver.try_recv(), Ok(SynthEvent::Off { .. })));
        app.handle_input(&[key(Key::A, true)], true, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(SynthEvent::On {
                input: crate::input::DEFAULT_INPUT_ID,
                id: 60,
                ..
            })
        ));
    }
}
