//! Edits stay in a stopped-session draft until the user applies them to Mixer.
mod band;
mod changes;
mod character;
mod controls;
mod drums;
mod history;
mod library;
mod portrait;
mod preview;
mod recovery;
mod roll;
mod sound_picker;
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
    synth_ui::{NamedSynth, note_name},
};
use eframe::egui::{self, Color32};
use engine::{
    instrument_set::{DrumKit, InstrumentSet},
    instrument_type::TrackRole,
    storage,
};
pub(crate) use preview::{Preview, PreviewInbox, PreviewMix};
pub(crate) type AudiblePlayers = [bool; config::MAX_BAND_MEMBERS];
const PITCHED_ROLES: [(TrackRole, &str); 3] = [
    (TrackRole::Lead, "Lead"),
    (TrackRole::Chordal, "Chords"),
    (TrackRole::Bass, "Bass"),
];
use crate::theme::{DYNAMICS as GOLD, LEVEL as ACCENT};

fn pitch_name(key: u8) -> String {
    format!("{} · {key}", note_name(key))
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
fn panel(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    ui.add_space(7.);
    crate::theme::panel(ui)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let color = match title {
                "Envelope" => crate::theme::ENVELOPE,
                "Shared voice" => crate::theme::TUNING,
                _ => ACCENT,
            };
            let heading = ui.colored_label(color, egui::RichText::new(title).strong().size(15.));
            ui.add_space(4.);
            content(ui);
            heading
        })
        .inner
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
    Refresh(Tab),
    Key(u8, u8, Velocity),
    Note(Box<SynthSettings>, u8, f64, Velocity, f64),
    Song(bool),
    DesignTrack(u8),
    Audition {
        pitch: u8,
        velocity: Velocity,
        duration: f64,
        step: Option<usize>,
    },
    Band,
    UpdateMix {
        audition: bool,
    },
    SoloCharacter,
    EditCharacter,
    EditVoice(TrackRole),
    EditKit,
    EditSong,
    ApplyCharacter,
    Message(String),
}

impl Action {
    fn note(
        settings: SynthSettings,
        pitch: u8,
        gain: f64,
        velocity: Velocity,
        duration: f64,
    ) -> Self {
        Self::Note(Box::new(settings), pitch, gain, velocity, duration)
    }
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
    editing_player: bool,
    refresh_preview: bool,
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
    ) -> Result<(), String> {
        let was_open = self.initialized;
        let saved = self.saved_song.take();
        if let Err(error) = self.open(song, synths, selected) {
            self.saved_song = saved;
            return Err(error);
        }
        if was_open {
            self.saved_song = saved;
            self.song_unsaved = self.draft.as_ref().map(|d| &d.song) != self.saved_song.as_ref();
        }
        self.enter(tab);
        Ok(())
    }
    pub fn open(
        &mut self,
        song: Song,
        synths: &[NamedSynth],
        selected: Option<u8>,
    ) -> Result<(), String> {
        let mut draft = Draft {
            song,
            kit: self.instruments().drums,
            patches: synths.iter().map(|s| (s.id, s.settings)).collect(),
        };
        draft.separate_tracks()?;
        if self.mixer_defaults.is_empty() {
            self.remember_mixer_defaults(synths);
        }
        self.track = draft
            .song
            .tracks
            .iter()
            .position(|t| Some(t.id) == selected)
            .unwrap_or(0);
        self.designer.references.clear_mixer();
        self.designer.focus(&draft.song, selected);
        self.draft = Some(draft);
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
        Ok(())
    }
    pub fn set_initial_character(&mut self, profile: storage::characters::Profile) {
        self.character.profile = profile;
    }

    pub fn set_band(&mut self, lineup: storage::bands::Lineup) {
        self.band.set_lineup(lineup);
    }
    pub fn initialize_character(&mut self) {
        if !self.initialized {
            self.initialized = true;
            match storage::bands::find(storage::bands::DIRECTORY, "default") {
                Ok(Some(lineup)) => self.band.set_lineup(lineup),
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
    pub fn set_live_patch(&mut self, id: u8, settings: SynthSettings) {
        if let Some(draft) = &mut self.draft
            && let Some((_, patch)) = draft.patches.iter_mut().find(|(slot, _)| *slot == id)
        {
            *patch = settings;
            self.dirty = self.baseline != self.draft;
            self.recovery.schedule();
            self.refresh_preview |= self.workspace.session_sound;
        }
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
                if let Some((_, _, initial)) = self
                    .mixer_defaults
                    .iter()
                    .find(|(slot, kind, _)| slot == id && *kind == i.kind)
                {
                    return initial != s;
                }
                // A new track can start with the instrument default or inherit a
                // character tone from its source. Neither is an explicit mixer edit.
                *s != i.kind.preset().settings
                    && !self
                        .mixer_defaults
                        .iter()
                        .any(|(_, kind, initial)| *kind == i.kind && initial == s)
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
        self.designer.scopes = output.map(|out| out.layers.clone());
        if tab == Tab::Sound {
            let song = &self.draft.as_ref().unwrap().song;
            let tracks = song
                .tracks
                .iter()
                .filter(|t| {
                    if self.workspace.session_sound {
                        Some(t.id) == self.designer.track
                    } else {
                        song.instrument(t.instrument_id)
                            .is_some_and(|i| t.resolved_role(i.kind) == self.workspace.role)
                    }
                })
                .map(|t| t.id);
            self.designer.playing = output.and_then(|out| out.preview_step(tracks));
        }
        let old_stack = self.stack(tab);
        let old_set = self.instruments();
        let old_kit = old_set.drums;
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if !self.message.is_empty() {
            ui.weak(&self.message);
        }
        ui.separator();
        let target = self.designer.target;
        let monitor = self.designer.monitor;
        if restored {
            self.designer.monitor = Default::default();
        }
        let draft = self.draft.as_mut().unwrap();
        let old_count = draft.song.tracks.len();
        let result = match tab {
            Tab::Song => {
                self.roll.tempo(ui, &mut draft.song);
                let selected = |song: &Song, index: usize| {
                    let track = song.tracks.get(index)?;
                    Some((track.id, song.instrument(track.instrument_id)?.kind))
                };
                let old = selected(&draft.song, self.track);
                self.tracks
                    .show(
                        ui,
                        draft,
                        &mut self.track,
                        &self.character.profile.instruments,
                        &self.designer.library,
                    )
                    .and_then(|restart| {
                        if restart {
                            draft.sync_patches();
                            self.refresh_preview = true;
                        }
                        let song = &mut draft.song;
                        if song.tracks.is_empty() {
                            ui.weak("Choose + Add track to start writing notes.");
                            return Ok(());
                        }
                        if old != selected(song, self.track) {
                            self.roll.focus(&song.tracks[self.track]);
                            self.designer.focus(song, Some(song.tracks[self.track].id));
                        }

                        self.roll.show(ui, song, self.track, playhead, &mut action)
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
                for (role, _) in PITCHED_ROLES {
                    if old_set.pitched_voice(role)
                        != self.character.profile.instruments.pitched_voice(role)
                    {
                        self.workspace.role = role;
                    }
                }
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
        let switched = old_stack != self.stack(tab);
        if switched {
            self.designer.step = 0;
            self.designer.linked_preview = false;
            self.checkpoint(tab);
            self.refresh_preview = true;
        }
        let edited = restored || (input && self.record(tab));
        self.dragging = (self.dragging || edited) && ui.input(|i| i.pointer.primary_down());
        let draft = self.draft.as_ref().unwrap();
        if !switched
            && tab == Tab::Sound
            && (edited || target != self.designer.target || monitor != self.designer.monitor)
        {
            self.designer.linked_preview = true;
            let selected_preset = edited
                && self.selected_sound(draft).is_ok_and(|sound| {
                    sound_picker::matching_name(&self.designer.library, &sound).is_some()
                });
            if (self.editing_player && matches!(self.playing, Some(Action::Band)))
                || (selected_preset && self.playing.is_some())
            {
                self.refresh_preview = true;
            } else if let Some(out) = output {
                let previous = (self.workspace.session_sound && target != self.designer.target)
                    .then_some(target);
                self.update_sound_preview(out, previous);
            }
        }
        self.refresh_preview |= added
            || (edited && !matches!(tab, Tab::Song | Tab::Sound))
            || (restored && tab == Tab::Song);
        if edited || added {
            self.validation = if tab == Tab::Song
                && playhead.is_some()
                && !self.refresh_preview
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
        let refresh = std::mem::take(&mut self.refresh_preview);
        if let Err(e) = result.and_then(|_| {
            if refresh
                && matches!(
                    action,
                    Action::None
                        | Action::Message(_)
                        | Action::Note(..)
                        | Action::Key(..)
                        | Action::Audition { .. }
                )
            {
                self.act(Action::Refresh(tab), output, rate)?;
            }
            self.act(action, output, rate)
        }) {
            self.error = e;
        }
    }
}
