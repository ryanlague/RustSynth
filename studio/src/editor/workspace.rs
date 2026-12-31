//! The character owns its pitched patches and references a named drum kit.
use super::*;
use engine::constants::MIDI_MAX_PITCH;
use engine::{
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
        set.pitched_voice(self.role)
            .expect("pitched editor role")
            .settings()
    }
    pub fn voice<'a>(&self, set: &'a mut InstrumentSet) -> &'a mut PitchedVoice {
        set.pitched_voice_mut(self.role)
            .expect("pitched editor role")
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
            for (role, label) in PITCHED_ROLES {
                if ui
                    .selectable_label(!self.session_sound && self.role == role, label)
                    .clicked()
                {
                    designer.monitor = Default::default();
                    self.session_sound = false;
                    self.role = role;
                }
            }
            ui.separator();
            if ui
                .selectable_label(self.session_sound, "Mixer synth")
                .clicked()
            {
                designer.monitor = Default::default();
                self.session_sound = true;
            }
        });
        if self.session_sound {
            return designer.show(ui, &draft.song, &mut draft.patches, action);
        }
        let set = &mut profile.instruments;
        let before = self.component_sound(*set);
        ui.horizontal_wrapped(|ui| {
            character::voice(ui, self.voice(set), &designer.library);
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
        let mut patch = self.component_sound(*set);
        if before.oscillators != patch.oscillators {
            designer.monitor = Default::default();
        }
        let original = patch;
        let voice = self.voice(set);
        if let Some((name, mut saved)) = designer.references.resolve(
            changes::Target::Role(profile.id, self.role),
            &patch,
            &designer.library,
            &voice.preset.name(),
        ) {
            saved.mode = self
                .saved
                .as_ref()
                .and_then(|p| p.instruments.pitched_voice(self.role))
                .map_or_else(|| voice.mode.unwrap_or(saved.mode), |v| v.settings().mode);
            if let Some(role) = self
                .saved
                .as_ref()
                .and_then(|p| p.instruments.pitched_voice(self.role))
                && role.preset.name() == name
                && role.phrase.is_some()
            {
                saved.phrase = role.phrase;
            }
            if changes::show(ui, name, &mut patch, &saved) {
                designer.monitor = Default::default();
            }
        }
        designer.controls(ui, &mut patch, action, true);
        if patch != original {
            voice.set_settings(patch);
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
                .add(egui::DragValue::new(&mut pitch).range(0..=MIDI_MAX_PITCH))
                .changed()
            {
                kit.pitches.insert(self.component, pitch);
            }
            if ui.button("▶ Component").clicked() {
                *action = Action::note(*patch, pitch, 1., Velocity::default(), 0.35);
            }
        });
        if let Some(saved) = self
            .saved_kit
            .as_ref()
            .and_then(|kit| kit.sounds.get(&self.component))
        {
            changes::show(ui, &kit.name, patch, saved);
        }
        designer.controls(ui, patch, action, false);
        if let Action::Audition {
            pitch,
            velocity,
            duration,
            ..
        } = *action
        {
            *action = Action::note(*patch, pitch, 1., velocity, duration);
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
    pub fn sound_name(&self, patch: &SynthSettings) -> &str {
        sound_picker::matching_name(&self.designer.library, patch).unwrap_or("Custom")
    }

    pub fn live_sound(&self, tab: Tab) -> Option<SynthSettings> {
        let draft = self.draft.as_ref()?;
        match tab {
            Tab::Sound => self.audition_sound(draft).ok(),
            Tab::Drums => self
                .workspace
                .kit
                .as_ref()?
                .sounds
                .get(&self.workspace.component)
                .copied(),
            Tab::Band => Some(
                self.workspace
                    .component_sound(self.band.selected().instruments),
            ),
            Tab::Character => Some(self.workspace.component_sound(self.instruments())),
            Tab::Song => {
                let track = draft.song.tracks.get(self.track)?;
                let slot = draft.song.instrument(track.instrument_id)?;
                Some(
                    self.instruments()
                        .sound(slot.kind, track.resolved_role(slot.kind)),
                )
            }
        }
    }

    pub fn enter(&mut self, tab: Tab) {
        if tab == Tab::Band && self.editing_player {
            self.editing_player = false;
            self.refresh_preview = true;
        }
        self.refresh_preview |= self.designer.linked_preview
            || self.designer.monitor.active()
            || self.workspace.session_sound
            || matches!(self.playing, Some(Action::Band(_)))
                != (tab == Tab::Band || self.editing_player)
            || matches!(self.playing, Some(Action::DesignTrack(_)));
        self.designer.step = 0;
        self.designer.linked_preview = false;
        self.designer.monitor = Default::default();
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
    pub(super) fn selected_sound(&self, draft: &Draft) -> Result<SynthSettings, String> {
        self.target_sound(draft).ok_or("Select a sound".into())
    }

    pub(super) fn audition_sound(&self, draft: &Draft) -> Result<SynthSettings, String> {
        Ok(self.designer.monitor.preview(self.selected_sound(draft)?))
    }

    pub(super) fn preview_patches(
        &self,
        draft: &Draft,
        sound: SynthSettings,
    ) -> Vec<(u8, SynthSettings)> {
        let song = &draft.song;
        let role_instruments = song.tracks.iter().filter_map(|track| {
            let i = song.instrument(track.instrument_id)?;
            (track.resolved_role(i.kind) == self.workspace.role).then_some(i)
        });
        // A piano score may be sung by several voices. Switching one of them
        // to a dry sound must not replace the other voices in the preview.
        let set = self.instruments();
        let vocal = || {
            sound.formants.is_some()
                || PITCHED_ROLES.iter().any(|(role, _)| {
                    set.pitched_voice(*role)
                        .is_some_and(|v| v.settings().formants.is_some())
                })
        };
        let mut kinds = std::collections::BTreeSet::new();
        let mut ids = std::collections::BTreeSet::new();
        if self.workspace.session_sound {
            if let Some(i) = song.instrument(self.designer.target) {
                kinds.insert(i.kind);
            }
        } else if vocal() {
            ids.extend(role_instruments.map(|i| i.id));
        } else {
            kinds.extend(role_instruments.map(|i| i.kind));
        }
        song.instruments
            .iter()
            .filter(|i| i.drum_map.is_empty() && (ids.contains(&i.id) || kinds.contains(&i.kind)))
            .map(|i| (i.id, sound))
            .collect()
    }

    pub(super) fn update_sound_preview(&self, output: &AudioOutput, previous: Option<u8>) {
        let Some(draft) = self.draft.as_ref() else {
            return;
        };
        let Ok(sound) = self.audition_sound(draft) else {
            return;
        };
        let mut patches = self.preview_patches(draft, sound);
        // When moving between mixer kinds, release the previous audition group.
        if let Some(old) = previous.and_then(|id| draft.song.instrument(id))
            && !patches.iter().any(|(id, _)| *id == old.id)
        {
            patches.extend(draft.patches.iter().copied().filter(|(id, _)| {
                draft
                    .song
                    .instrument(*id)
                    .is_some_and(|i| i.kind == old.kind && i.drum_map.is_empty())
            }));
        }
        output.update_sounds(&patches, sound);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fur_elise_previews_the_same_edit_across_all_piano_roles() {
        let mut editor = Editor::default();
        let mut song = storage::songs::get("fur_elise").unwrap();
        // Start every part together so a missed update is audible immediately.
        let events = song.tracks[0].events.clone();
        for track in &mut song.tracks {
            track.events.clone_from(&events);
        }
        editor.open(song, &[], None).unwrap();
        editor.character.profile = storage::characters::get("Linnet").unwrap();
        let draft = editor.draft.as_ref().unwrap();
        let original = draft.clone();
        let patch = InstrumentKind::Piano.preset().settings;
        let mut silent = patch;
        for layer in silent.oscillators.active_mut() {
            layer.level = 0.;
        }
        let ids = draft.song.tracks.iter().map(|t| t.id).collect();
        let mut mix = PreviewMix::default();
        mix.replace(Some(
            Preview::song(&draft.song, 44100, 0., &[(ids, editor.instruments())], &[]).unwrap(),
        ));
        for role in [TrackRole::Lead, TrackRole::Chordal, TrackRole::Bass] {
            editor.workspace.role = role;
            let patches = editor.preview_patches(draft, silent);
            assert_eq!(patches.len(), 6);
            let beat = mix.beat();
            mix.update_sounds(&patches, silent);
            assert_eq!(mix.beat(), beat);
            assert!((0..128).all(|_| mix.next() == Some(0.)));
            mix.update_sounds(&editor.preview_patches(draft, patch), patch);
            assert!((0..128).any(|_| mix.next().unwrap().abs() > 0.001));
        }
        assert!(*draft == original);
    }

    #[test]
    fn vocal_edits_keep_other_roles_on_their_own_phrase() {
        let mut editor = Editor::default();
        editor
            .open(storage::songs::get("fur_elise").unwrap(), &[], None)
            .unwrap();
        let draft = editor.draft.as_ref().unwrap();
        editor.character.profile = storage::characters::get("Nightingale").unwrap();
        let sound = editor.instruments().lead.settings();
        editor.workspace.role = TrackRole::Lead;
        let patches = editor.preview_patches(draft, sound);
        let piano = InstrumentKind::Piano.preset().settings;
        let replacement = editor.preview_patches(draft, piano);
        assert!(
            patches
                .iter()
                .map(|p| p.0)
                .eq(replacement.iter().map(|p| p.0))
        );
        for t in &draft.song.tracks {
            let kind = draft.song.instrument(t.instrument_id).unwrap().kind;
            assert_eq!(
                patches.iter().any(|(id, _)| *id == t.instrument_id),
                t.resolved_role(kind) == TrackRole::Lead
            );
        }
    }

    #[test]
    fn mixer_preview_links_matching_kinds_only() {
        let mut editor = Editor::default();
        editor
            .open(storage::songs::get("dammit").unwrap(), &[], None)
            .unwrap();
        editor.workspace.session_sound = true;
        let draft = editor.draft.as_ref().unwrap();
        let guitars: Vec<_> = draft
            .song
            .instruments
            .iter()
            .filter(|i| i.kind == InstrumentKind::Guitar)
            .map(|i| i.id)
            .collect();
        assert!(guitars.len() > 1);
        editor.designer.target = guitars[0];
        let sound = editor.audition_sound(draft).unwrap();
        let patches = editor.preview_patches(draft, sound);
        assert_eq!(
            patches,
            guitars
                .into_iter()
                .map(|id| (id, sound))
                .collect::<Vec<_>>()
        );
    }
}
