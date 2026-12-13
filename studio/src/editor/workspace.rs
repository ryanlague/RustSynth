//! The character owns its pitched patches and references a named drum kit.
use super::*;
use rust_synth_engine::{
    instrument_set::{KitFile, PitchedVoice},
    storage::characters::Profile,
};

pub(super) struct Workspace {
    pub role: TrackRole,
    pub session_sound: bool,
    pub song_mapping: bool,
    pub kit: Option<KitFile>,
    pub component: InstrumentKind,
    pub saved: Option<Profile>,
    pub saved_kit: Option<KitFile>,
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            role: TrackRole::Lead,
            session_sound: false,
            song_mapping: false,
            kit: None,
            component: InstrumentKind::Kick,
            saved: None,
            saved_kit: None,
        }
    }
}
impl Workspace {
    pub fn edited_kit(&self) -> Option<&KitFile> {
        self.kit
            .as_ref()
            .filter(|k| Some(*k) != self.saved_kit.as_ref())
    }
    pub fn initialize(&mut self, profile: &Profile) {
        if self.saved.is_none() {
            self.saved = Some(profile.clone());
        }
        if self.kit.is_none() {
            self.set_kit(profile.instruments.drums);
        }
    }
    pub fn set_kit(&mut self, kit: DrumKit) {
        self.kit = Some(kit.definition());
        self.saved_kit = self.kit.clone();
    }
    pub fn component_sound(&self, set: InstrumentSet) -> SynthSettings {
        set.sound(
            match self.role {
                TrackRole::Lead => InstrumentKind::LeadVoice,
                TrackRole::Bass => InstrumentKind::Bass,
                _ => InstrumentKind::Keys,
            },
            self.role,
        )
    }
    pub fn voice<'a>(&self, set: &'a mut InstrumentSet) -> &'a mut PitchedVoice {
        match self.role {
            TrackRole::Lead => &mut set.lead,
            TrackRole::Bass => &mut set.bass,
            _ => &mut set.chordal,
        }
    }

    pub fn sound(
        &mut self,
        ui: &mut egui::Ui,
        profile: &mut Profile,
        designer: &mut sounds::Designer,
        draft: &mut Draft,
        action: &mut Action,
    ) -> Result<(), String> {
        ui.horizontal_wrapped(|ui| {
            for (role, label) in [
                (TrackRole::Lead, "Lead"),
                (TrackRole::Chordal, "Chords"),
                (TrackRole::Bass, "Bass"),
            ] {
                if ui
                    .selectable_label(!self.session_sound && self.role == role, label)
                    .clicked()
                {
                    self.session_sound = false;
                    self.role = role;
                    *action = Action::Stop;
                }
            }
            ui.separator();
            if ui
                .selectable_label(self.session_sound, "Mixer synth")
                .clicked()
            {
                self.session_sound = true;
                *action = Action::Stop;
            }
        });
        if self.session_sound {
            return designer.show(ui, &draft.song, &mut draft.patches, action);
        }
        let set = &mut profile.instruments;
        ui.horizontal_wrapped(|ui| {
            character::voice(ui, self.voice(set), &designer.library);
            if ui.button("Reset to preset").clicked() {
                self.voice(set).patch = None;
            }
            let track = draft.song.tracks.iter().find(|t| {
                draft
                    .song
                    .instrument(t.instrument_id)
                    .is_some_and(|i| t.resolved_role(i.kind) == self.role && !t.events.is_empty())
            });
            if ui
                .add_enabled(track.is_some(), egui::Button::new("▶ Track"))
                .on_disabled_hover_text("Add notes for this role in Song Editor")
                .clicked()
                && let Some(t) = track
            {
                *action = Action::DesignTrack(t.id);
            }
        });
        ui.weak("Editing this role creates a patch inside the character. Save the character to keep it, or save the sound here to reuse it.");
        let mut patch = self.component_sound(*set);
        let original = patch;
        designer.controls(ui, &mut patch, action);
        if patch != original {
            self.voice(set).patch = Some(patch);
        }
        Ok(())
    }

    pub fn drums(
        &mut self,
        ui: &mut egui::Ui,
        designer: &mut sounds::Designer,
        drums: &mut drums::Drums,
        draft: &mut Draft,
        action: &mut Action,
    ) -> Result<(), String> {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.song_mapping, false, "Character kit");
            ui.selectable_value(&mut self.song_mapping, true, "Song mappings");
        });
        if self.song_mapping {
            return drums.show(ui, &mut draft.song, &mut draft.kit, action);
        }
        if self.kit != self.saved_kit && ui.button("Reset kit edits").clicked() {
            self.kit = self.saved_kit.clone();
        }
        let kit = self.kit.as_mut().ok_or("No drum kit")?;
        ui.horizontal_wrapped(|ui| {
            ui.strong(&kit.name);
            for kind in kit.sounds.keys() {
                ui.selectable_value(&mut self.component, *kind, kind.preset().name);
            }
            if ui.button("+ Drum track").clicked() {
                match drums::Drums::add_track(&mut draft.song, kit.mappings.clone()) {
                    Ok(_) => *action = Action::Message("Drum track added to song".into()),
                    Err(e) => *action = Action::Message(e),
                }
            }
        });
        ui.weak("Save under a new kit name to attach a private copy to this character. Save the character afterward. Existing songs keep their note maps.");
        let patch = kit
            .sounds
            .get_mut(&self.component)
            .ok_or("Missing drum component")?;
        let mut pitch = kit.pitches.get(&self.component).copied().unwrap_or(60);
        ui.horizontal(|ui| {
            ui.label("Trigger pitch");
            if ui
                .add(egui::DragValue::new(&mut pitch).range(0..=127))
                .changed()
            {
                kit.pitches.insert(self.component, pitch);
            }
            if ui.button("▶ Component").clicked() {
                *action = Action::Note(*patch, pitch, 1., 0.35);
            }
        });
        designer.controls(ui, patch, action);
        if let Action::DesignNote(p, d) = *action {
            *action = Action::Note(*patch, p, 1., d);
        }
        ui.collapsing("Default MIDI mappings", |ui| {
            drums::Drums::mapping(
                ui,
                &mut kit.mappings,
                |kind, key| {
                    (
                        kit.sounds[&kind],
                        kit.pitches.get(&kind).copied().unwrap_or(key),
                    )
                },
                action,
            )
        })
        .body_returned
        .transpose()?;
        Ok(())
    }
}

impl Editor {
    pub fn edits_session(&self, tab: Tab) -> bool {
        matches!(
            self.stack(tab),
            history::Target::Mixer | history::Target::Song
        )
    }
    pub fn character_name(&self) -> &str {
        &self.character.profile.name
    }
    pub fn character_changed(&self) -> bool {
        self.workspace
            .saved
            .as_ref()
            .is_some_and(|s| s != &self.character.profile)
    }
    pub fn mark_song_saved(&mut self) {
        self.song_unsaved = false;
        self.saved_song = self.draft.as_ref().map(|d| d.song.clone());
    }
    pub fn song_changed(&self) -> bool {
        self.song_unsaved
    }
    pub fn enter(&mut self, tab: Tab) {
        self.dragging = false;
        if tab != Tab::Sound {
            self.workspace.session_sound = false;
        }
        if tab == Tab::Character {
            self.workspace.song_mapping = false;
        }
        if tab == Tab::Drums && self.workspace.kit == self.workspace.saved_kit {
            self.workspace
                .set_kit(self.character.profile.instruments.drums);
        }
        self.checkpoint(tab);
    }
    fn target_sound(&self, draft: &Draft) -> Option<SynthSettings> {
        if self.workspace.session_sound {
            draft.settings(self.designer.target)
        } else {
            Some(
                self.workspace
                    .component_sound(self.character.profile.instruments),
            )
        }
    }
    pub(super) fn audition_sound(&self, draft: &Draft) -> Result<SynthSettings, String> {
        self.target_sound(draft).ok_or("Select a sound".into())
    }
}
