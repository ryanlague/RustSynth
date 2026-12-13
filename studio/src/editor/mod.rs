//! Edits stay in a stopped-session draft until the user applies them to Mixer.
mod band;
mod character;
mod controls;
mod drums;
mod history;
mod library;
mod preview;
mod recovery;
mod roll;
mod sounds;
mod tracks;
mod workspace;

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
pub(crate) use preview::{Preview, PreviewInbox, PreviewMix};
use rust_synth_engine::{
    instrument_set::{DrumKit, InstrumentSet},
    instrument_type::TrackRole,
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
    pub const TOOLS: [Self; 4] = [Self::Sound, Self::Drums, Self::Song, Self::Band];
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
#[derive(Clone)]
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
    EditVoice(TrackRole),
    EditKit,
    EditSong,
    ApplyCharacter,
    Message(String),
}
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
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
    changes: history::Changes,
    recovery: recovery::Recovery,
    workspace: workspace::Workspace,
    tracks: tracks::Tracks,
    loop_end: Option<f64>,
    playing: Option<Action>,
    saved_song: Option<Song>,
    song_unsaved: bool,
    baseline: Option<Draft>,
    mixer_defaults: Vec<(u8, InstrumentKind, SynthSettings)>,
    validation: Option<String>,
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
    pub fn open_session(
        &mut self,
        song: Song,
        synths: &[NamedSynth],
        selected: Option<u8>,
        tab: Tab,
    ) {
        let was_open = self.initialized;
        let saved = self.saved_song.take();
        self.open(song, synths, selected);
        if was_open {
            self.saved_song = saved;
            self.song_unsaved = self.draft.as_ref().map(|d| &d.song) != self.saved_song.as_ref();
        }
        self.enter(tab);
    }
    pub fn open(&mut self, song: Song, synths: &[NamedSynth], selected: Option<u8>) {
        if self.mixer_defaults.is_empty() {
            self.remember_mixer_defaults(synths);
        }
        self.track = song
            .tracks
            .iter()
            .position(|t| Some(t.id) == selected)
            .unwrap_or(0);
        self.designer.focus(&song, selected);
        self.draft = Some(Draft {
            song,
            kit: self.instruments().drums,
            patches: synths.iter().map(|s| (s.id, s.settings)).collect(),
        });
        self.tracks = Default::default();
        self.start = 0.;
        self.dirty = false;
        self.dragging = false;
        self.loop_end = None;
        self.mark_song_saved();
        self.validation = None;
        self.changes.reset_song();
        self.message.clear();
        self.error.clear();
        self.refresh();
        match storage::sounds::patches(storage::sounds::DIRECTORY) {
            Ok(library) => self.designer.library = library,
            Err(e) => self.error = format!("Cannot load sounds · {e}"),
        }
        self.initialize_character();
        let kit = self.instruments().drums;
        let draft = self.draft.as_mut().unwrap();
        draft.kit = kit;
        draft.sync_patches();
        self.baseline = self.draft.clone();
        self.checkpoint(Tab::Song);
        self.checkpoint(Tab::Character);
        if let Err(e) = self.band.refresh() {
            self.error = format!("Cannot load characters · {e}");
        }
    }
    pub fn initialize_character(&mut self) {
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
        self.workspace.initialize(&self.character.profile);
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
    pub fn new_song(&mut self, rate: u32) {
        let song = tracks::blank(rate);
        let mut draft = Draft {
            song,
            patches: vec![],
            kit: self.character.profile.instruments.drums,
        };
        draft.sync_patches();
        self.mixer_defaults = draft
            .song
            .instruments
            .iter()
            .map(|i| (i.id, i.kind, i.kind.preset().settings))
            .collect();
        self.designer.focus(&draft.song, None);
        self.draft = Some(draft);
        self.saved_song = None;
        self.track = 0;
        self.start = 0.;
        self.loop_end = None;
        self.tracks = Default::default();
        self.refresh();
        self.validation = None;
        self.record(Tab::Song);
        self.changed();
    }
    pub fn instruments(&self) -> InstrumentSet {
        self.character.profile.instruments
    }
    // Capture the character tones before applying any explicit mixer patches.
    pub fn remember_mixer_defaults(&mut self, synths: &[NamedSynth]) {
        self.mixer_defaults = synths.iter().map(|s| (s.id, s.kind, s.settings)).collect();
    }
    pub fn mixer_overrides(&self) -> Vec<(u8, SynthSettings)> {
        let Some(draft) = &self.draft else {
            return vec![];
        };
        draft
            .patches
            .iter()
            .copied()
            .filter(|(id, s)| {
                let Some(i) = draft.song.instrument(*id) else {
                    return false;
                };
                let initial = self
                    .mixer_defaults
                    .iter()
                    .find(|(slot, kind, _)| slot == id && *kind == i.kind)
                    .map(|(_, _, settings)| *settings)
                    .unwrap_or(i.kind.preset().settings);
                initial != *s
            })
            .collect()
    }

    pub fn stop(output: Option<&AudioOutput>) {
        if let Some(out) = output {
            let _ = out.preview(None);
        }
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        tab: Tab,
        output: Option<&AudioOutput>,
        rate: u32,
        restored: bool,
    ) {
        if self.draft.is_none() {
            ui.spinner();
            return;
        }
        let input = ui.input(|i| !i.events.is_empty() || i.pointer.primary_down());
        let mut action = Action::None;
        let playhead = output.and_then(AudioOutput::preview_beat);
        let old_stack = self.stack(tab);
        let old_kit = self.instruments().drums;
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if !self.message.is_empty() {
            ui.weak(&self.message);
        }
        ui.separator();
        let target = self.designer.target;
        let draft = self.draft.as_mut().unwrap();
        let old_count = draft.song.tracks.len();
        let result = match tab {
            Tab::Song => {
                self.roll.tempo(ui, &mut draft.song);
                let old = self.track;
                ui.horizontal_wrapped(|ui| {
                    for (idx, t) in draft.song.tracks.iter().enumerate() {
                        let name = draft
                            .song
                            .instrument(t.instrument_id)
                            .map_or("?", |i| i.label());
                        ui.selectable_value(&mut self.track, idx, format!("{} · {name}", t.id));
                    }
                });
                self.tracks
                    .show(
                        ui,
                        &mut draft.song,
                        &mut self.track,
                        self.character.profile.instruments.drums,
                    )
                    .and_then(|structure| {
                        if structure {
                            draft.sync_patches();
                            Self::stop(output);
                        }
                        let song = &mut draft.song;
                        if song.tracks.is_empty() {
                            ui.weak("Choose an instrument and add a track.");
                            return Ok(());
                        }
                        if old != self.track || structure {
                            self.roll.focus(&song.tracks[self.track]);
                            self.designer.focus(song, Some(song.tracks[self.track].id));
                        }

                        let role = song.tracks[self.track].role;
                        let result = self.roll.show(ui, song, self.track, playhead, &mut action);
                        if role != song.tracks[self.track].role {
                            Self::stop(output);
                        }
                        result
                    })
            }
            Tab::Drums => {
                self.workspace
                    .drums(ui, &mut self.designer, &mut self.drums, draft, &mut action)
            }
            Tab::Sound => self.workspace.sound(
                ui,
                &mut self.character.profile,
                &mut self.designer,
                draft,
                &mut action,
            ),
            Tab::Band => {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(&self.character.profile.name);
                    if ui
                        .button(format!("Use on Player {}", self.band.player_number()))
                        .clicked()
                    {
                        action = Action::ApplyCharacter;
                    }
                    ui.weak("Select a player below to replace its character.");
                });
                self.band.show(ui, &draft.song, &mut action)
            }
            Tab::Character => {
                self.character.show(
                    ui,
                    self.workspace.edited_kit(),
                    &self.designer.library,
                    self.band.player_number(),
                    &mut action,
                );
                Ok(())
            }
        };
        let added = tab == Tab::Drums && draft.song.tracks.len() > old_count;
        if added {
            draft.sync_patches();
            self.track = draft.song.tracks.len() - 1;
            self.roll.focus(&draft.song.tracks[self.track]);
            if !self.workspace.song_mapping {
                self.record(Tab::Song);
            }
        }
        if old_kit != self.instruments().drums && self.workspace.kit == self.workspace.saved_kit {
            self.workspace.set_kit(self.instruments().drums);
        }
        if old_stack != self.stack(tab) {
            self.checkpoint(tab);
            Self::stop(output);
        }
        let edited = restored || (input && self.record(tab));
        self.dragging = (self.dragging || edited) && ui.input(|i| i.pointer.primary_down());
        let draft = self.draft.as_ref().unwrap();
        if tab == Tab::Sound
            && (edited || target != self.designer.target)
            && let Some(out) = output
            && let Ok(sound) = self.audition_sound(draft)
        {
            if self.workspace.session_sound {
                out.update_sounds(&draft.patches, sound);
            } else {
                let patches: Vec<_> = draft
                    .song
                    .tracks
                    .iter()
                    .filter_map(|t| {
                        let i = draft.song.instrument(t.instrument_id)?;
                        (t.resolved_role(i.kind) == self.workspace.role).then_some((i.id, sound))
                    })
                    .collect();
                out.update_sounds(&patches, sound);
            }
        }
        if edited && !matches!(tab, Tab::Song | Tab::Sound) {
            Self::stop(output);
        }
        if edited || added {
            self.validation = if tab == Tab::Song
                && playhead.is_some()
                && let Some(out) = output
            {
                crate::live_engine::SequenceEdit::new(&draft.song)
                    .map(|edit| out.update_preview(edit))
                    .err()
            } else {
                draft.song.validate().err()
            };
        }
        if let Some(e) = &self.validation {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        if let Err(e) = result.and_then(|_| self.act(action, output, rate)) {
            self.error = e;
        }
    }
}
