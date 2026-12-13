//! Edits stay in a stopped-session draft until the user applies them to Mixer.
mod band;
mod character;
mod drums;
mod library;
mod preview;
mod roll;
mod sounds;

use crate::{
    audio_output::AudioOutput,
    config,
    live_engine::SynthSettings,
    looper::Velocity,
    presets::InstrumentKind,
    song::{Song, SongTrack},
    synth_ui::NamedSynth,
};
use eframe::egui::{self, Color32};
pub(crate) use preview::{Preview, PreviewMix};
use rust_synth_engine::{
    instrument_set::{DrumKit, InstrumentSet},
    storage,
};
const ACCENT: Color32 = Color32::from_rgb(96, 210, 182);
const GOLD: Color32 = Color32::from_rgb(248, 192, 102);

fn pitch_name(key: u8) -> String {
    let names = [
        "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
    ];
    format!(
        "{}{} · {key}",
        names[(key % 12) as usize],
        i16::from(key) / 12 - 1
    )
}
fn kit_picker(ui: &mut egui::Ui, kit: &mut DrumKit) {
    egui::ComboBox::from_id_salt("kit")
        .selected_text(kit.name())
        .show_ui(ui, |ui| {
            for k in DrumKit::all() {
                ui.selectable_value(kit, k, k.name());
            }
        });
}
fn panel(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(7.);
    egui::Frame::group(ui.style())
        .fill(Color32::from_rgb(32, 36, 42))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.colored_label(ACCENT, egui::RichText::new(title).strong());
            ui.add_space(4.);
            content(ui);
        });
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Song,
    Sound,
    Drums,
    Character,
    Band,
}
impl Tab {
    pub const ALL: [Self; 5] = [
        Self::Song,
        Self::Sound,
        Self::Drums,
        Self::Character,
        Self::Band,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::Song => "Song Editor",
            Self::Sound => "Sound Designer",
            Self::Drums => "Drum Kit Editor",
            Self::Character => "Character Designer",
            Self::Band => "Band Simulator",
        }
    }
}
enum Action {
    None,
    Stop,
    Key(u8, u8, Velocity),
    Note(SynthSettings, u8, f64, f64),
    Song(bool),
    DesignTrack(u8),
    DesignNote(u8, f64),
    Band(Option<usize>),
    EditCharacter,
    ApplyCharacter,
    CharacterSong,
    Message(String),
}
#[derive(Clone, PartialEq)]
pub struct Draft {
    pub song: Song,
    pub patches: Vec<(u8, SynthSettings)>,
    kit: DrumKit,
}
impl Draft {
    pub fn settings(&self, id: u8) -> Option<SynthSettings> {
        self.patches
            .iter()
            .find(|(slot, _)| *slot == id)
            .map(|(_, s)| *s)
    }
}
#[derive(Default)]
pub struct Editor {
    pub draft: Option<Draft>,
    history: Vec<Draft>,
    redo: Vec<Draft>,
    dragging: bool,
    pub dirty: bool,
    track: usize,
    start: f64,
    roll: roll::Roll,
    drums: drums::Drums,
    designer: sounds::Designer,
    band: band::Band,
    character: character::CharacterDesigner,
    pub navigate: Option<Tab>,
    initialized: bool,
    message: String,
    error: String,
}
impl Editor {
    pub fn open(&mut self, song: Song, synths: &[NamedSynth], selected: Option<u8>) {
        self.track = song
            .tracks
            .iter()
            .position(|t| Some(t.id) == selected)
            .unwrap_or(0);
        self.designer.focus(&song, selected);
        self.draft = Some(Draft {
            song,
            kit: DrumKit::default(),
            patches: synths.iter().map(|s| (s.id, s.settings)).collect(),
        });
        self.start = 0.;
        self.dirty = false;
        self.dragging = false;
        self.history.clear();
        self.redo.clear();
        self.message.clear();
        self.error.clear();
        self.refresh();
        match storage::sounds::patches(storage::sounds::DIRECTORY) {
            Ok(library) => self.designer.library = library,
            Err(e) => self.error = format!("Cannot load sounds · {e}"),
        }
        if !self.initialized {
            self.initialized = true;
            match storage::bands::find(storage::bands::DIRECTORY, "default") {
                Ok(Some(lineup)) => {
                    self.band.set_lineup(lineup);
                    self.character.profile = self.band.selected().clone();
                }
                Ok(None) => {}
                Err(e) => self.error = e,
            }
        }
        if let Err(e) = self.band.refresh() {
            self.error = format!("Cannot load characters · {e}");
        }
    }
    fn refresh(&mut self) {
        self.band.reset();
        if let Some(draft) = &self.draft {
            self.track = self.track.min(draft.song.tracks.len().saturating_sub(1));
            if let Some(t) = draft.song.tracks.get(self.track) {
                self.roll.focus(t);
            }
        }
    }
    fn push_history(history: &mut Vec<Draft>, previous: Draft) {
        if history.len() >= 24 {
            history.remove(0);
        }
        history.push(previous);
    }
    fn restore(&mut self, undo: bool) {
        let (from, to) = if undo {
            (&mut self.history, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.history)
        };
        if let Some(prev) = from.pop() {
            to.push(self.draft.replace(prev).unwrap());
            self.dirty = true;
            self.refresh();
        }
    }
    pub fn stop(output: Option<&AudioOutput>) {
        if let Some(out) = output {
            let _ = out.preview(None);
        }
    }
    pub fn show(&mut self, ui: &mut egui::Ui, tab: Tab, output: Option<&AudioOutput>, rate: u32) {
        let Some(draft) = &self.draft else {
            ui.spinner();
            return;
        };
        let old_target = self.designer.target;
        let mut action = Action::None;
        let mut restore = None;
        let end = f64::from(draft.song.settings.beats) - 0.001;
        let playhead = output.and_then(AudioOutput::preview_beat);
        ui.horizontal_wrapped(|ui| {
            ui.heading(tab.title());
            if matches!(tab, Tab::Band | Tab::Character) {
                return;
            }
            if self.dirty {
                ui.colored_label(GOLD, "Edited");
            }
            if ui
                .add_enabled(!self.history.is_empty(), egui::Button::new("Undo"))
                .clicked()
            {
                restore = Some(true);
            }
            if ui
                .add_enabled(!self.redo.is_empty(), egui::Button::new("Redo"))
                .clicked()
            {
                restore = Some(false);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("From beat");
            ui.add(
                egui::DragValue::new(&mut self.start)
                    .speed(0.25)
                    .range(0.0..=end),
            );
            if tab != Tab::Band && ui.button("▶ Preview song").clicked() {
                action = if tab == Tab::Character {
                    Action::CharacterSong
                } else {
                    Action::Song(false)
                };
            }
            if tab == Tab::Song && ui.button("▶ Track").clicked() {
                action = Action::Song(true);
            }
            if ui.button("■ Stop").clicked() {
                action = Action::Stop;
            }
            if let Some(b) = playhead {
                ui.colored_label(ACCENT, format!("Beat {b:.2}"));
            }
            ui.weak("Preview uses the primary output");
        });
        let mut edited = restore.is_some();
        if let Some(undo) = restore {
            self.restore(undo);
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if !self.message.is_empty() {
            ui.weak(&self.message);
        }
        ui.separator();
        let draft = self.draft.as_mut().unwrap();
        // Keep a single undo step per gesture. Idle audio repaints need no copy.
        let previous = (!matches!(tab, Tab::Band | Tab::Character)
            && ui.input(|i| !i.events.is_empty() || i.pointer.primary_down()))
        .then(|| draft.clone());
        let song = &mut draft.song;
        let result = match tab {
            Tab::Song => {
                self.roll.tempo(ui, song);
                let old = self.track;
                ui.horizontal_wrapped(|ui| {
                    for (idx, t) in song.tracks.iter().enumerate() {
                        let name = song.instrument(t.instrument_id).map_or("?", |i| i.label());
                        ui.selectable_value(&mut self.track, idx, format!("{} · {name}", t.id));
                    }
                });
                if song.tracks.is_empty() {
                    ui.weak("Add tracks in Mixer to start writing.");
                    Ok(())
                } else {
                    if old != self.track {
                        self.roll.focus(&song.tracks[self.track]);
                        self.designer.focus(song, Some(song.tracks[self.track].id));
                    }
                    self.roll.show(ui, song, self.track, playhead, &mut action)
                }
            }
            Tab::Drums => {
                let result = self.drums.show(ui, song, &mut draft.kit, &mut action);
                for i in &song.instruments {
                    if !draft.patches.iter().any(|(id, _)| *id == i.id) {
                        draft.patches.push((i.id, i.kind.preset().settings));
                    }
                }
                if previous
                    .as_ref()
                    .is_some_and(|p| song.tracks.len() != p.song.tracks.len())
                {
                    self.track = song.tracks.len() - 1;
                    self.roll.focus(&song.tracks[self.track]);
                }
                result
            }
            Tab::Sound => self
                .designer
                .show(ui, song, &mut draft.patches, &mut action),
            Tab::Band => self.band.show(ui, song, &mut action),
            Tab::Character => {
                self.character.show(
                    ui,
                    &self.designer.library,
                    self.band.player_number(),
                    &mut action,
                );
                Ok(())
            }
        };
        if let Some(previous) = previous
            && *draft != previous
        {
            if !self.dragging {
                Self::push_history(&mut self.history, previous);
            }
            self.dragging = true;
            self.dirty = true;
            self.redo.clear();
            self.band.reset();
            self.error.clear();
            self.message.clear();
            edited = true;
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.dragging = false;
        }
        if tab == Tab::Sound
            && (edited || old_target != self.designer.target)
            && let Some(out) = output
            && let Some(sound) = draft.settings(self.designer.target)
        {
            out.update_sounds(&draft.patches, sound);
        }
        if edited && !matches!(tab, Tab::Song | Tab::Sound) {
            Self::stop(output);
        }
        let validation = if edited
            && tab == Tab::Song
            && let Some(out) = output
        {
            crate::live_engine::SequenceEdit::new(&draft.song).map(|edit| out.update_preview(&edit))
        } else {
            draft.song.validate()
        };
        if let Err(e) = validation {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        if let Err(e) = result.and_then(|_| self.act(action, output, rate)) {
            self.error = e;
        }
    }
    fn act(
        &mut self,
        action: Action,
        output: Option<&AudioOutput>,
        rate: u32,
    ) -> Result<(), String> {
        let draft = self.draft.as_ref().unwrap();
        let song = &draft.song;
        let action = if let Action::Key(id, pitch, velocity) = action {
            let slot = song.instrument(id).ok_or("Missing instrument")?;
            if let Some(r) = slot
                .drum_map
                .iter()
                .find(|r| (r.first..=r.last).contains(&pitch))
            {
                drums::hit(draft.kit, *r, pitch, velocity)
            } else {
                Action::Note(
                    draft.settings(id).ok_or("Missing synth")?,
                    pitch,
                    velocity.gain(),
                    0.35,
                )
            }
        } else {
            action
        };
        let sound = match action {
            Action::None => return Ok(()),
            Action::Stop => {
                Self::stop(output);
                return Ok(());
            }
            Action::Message(message) => {
                self.message = message;
                self.error.clear();
                return Ok(());
            }
            Action::Note(settings, pitch, gain, duration) => {
                Preview::note(settings, pitch, gain, duration, rate)
            }
            Action::DesignTrack(id) => {
                let settings = draft
                    .settings(self.designer.target)
                    .ok_or("Missing synth")?;
                Preview::design_track(song, id, settings, rate, self.start)?
            }
            Action::DesignNote(pitch, duration) => {
                let settings = draft
                    .settings(self.designer.target)
                    .ok_or("Missing synth")?;
                Preview::design_note(settings, pitch, duration, rate)
            }
            Action::Song(solo) => {
                let ids = if solo {
                    vec![song.tracks.get(self.track).ok_or("Select a track")?.id]
                } else {
                    song.tracks.iter().map(|t| t.id).collect()
                };
                Preview::song(
                    song,
                    rate,
                    self.start,
                    &[(
                        ids,
                        InstrumentSet {
                            drums: draft.kit,
                            ..Default::default()
                        },
                    )],
                    &draft.patches,
                )?
            }
            Action::EditCharacter => {
                Self::stop(output);
                self.character.profile = self.band.selected().clone();
                self.navigate = Some(Tab::Character);
                return Ok(());
            }
            Action::ApplyCharacter => {
                Self::stop(output);
                self.band.apply(self.character.profile.clone());
                self.navigate = Some(Tab::Band);
                return Ok(());
            }
            Action::CharacterSong => {
                let ids = song.tracks.iter().map(|t| t.id).collect();
                Preview::song(
                    song,
                    rate,
                    self.start,
                    &[(ids, self.character.profile.instruments)],
                    &[],
                )?
            }
            Action::Band(solo) => {
                Preview::song(song, rate, self.start, &self.band.players(solo), &[])?
            }
            Action::Key(..) => unreachable!(),
        };
        self.error.clear();
        output
            .ok_or("Audio output unavailable")?
            .preview(Some(sound))
    }
}
