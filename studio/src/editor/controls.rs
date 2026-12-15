//! Fixed editor controls and preview actions shared across character tools.
use super::*;
impl Editor {
    pub fn header(
        &mut self,
        ui: &mut egui::Ui,
        tab: Tab,
        output: Option<&AudioOutput>,
        rate: u32,
    ) -> bool {
        if self.draft.is_none() {
            return false;
        }
        self.recovery_ui(ui, output, tab);
        let shortcuts = ui.is_enabled()
            && !ui.ctx().wants_keyboard_input()
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.ctx().memory(|m| m.top_modal_layer().is_none());
        let mut action = Action::None;
        let mut restore = None;
        let playhead = output.and_then(AudioOutput::preview_beat);
        let (undo, redo) = self.available(tab);
        if shortcuts {
            ui.input_mut(|i| {
                use egui::{Key, Modifiers};
                if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                    || i.consume_key(Modifiers::COMMAND, Key::Y)
                {
                    restore = redo.then_some(false);
                } else if i.consume_key(Modifiers::COMMAND, Key::Z) {
                    restore = undo.then_some(true);
                }
                if i.consume_key(Modifiers::NONE, Key::Space) {
                    action = if playhead.is_some() {
                        Action::Stop
                    } else if tab == Tab::Band {
                        Action::Band(None)
                    } else {
                        Action::Song(false)
                    };
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if tab != Tab::Character {
                ui.heading(tab.title());
            }
            if self.character_changed() {
                ui.colored_label(GOLD, "Character unsaved");
            }
            if self.song_changed() {
                ui.colored_label(GOLD, "Song unsaved");
            }
            if self.workspace.kit != self.workspace.saved_kit {
                ui.colored_label(GOLD, "Kit unsaved");
            }
            if self.dirty {
                ui.weak("Mixer pending");
            }
            if ui.add_enabled(undo, egui::Button::new("Undo")).clicked() {
                restore = Some(true);
            }
            if ui.add_enabled(redo, egui::Button::new("Redo")).clicked() {
                restore = Some(false);
            }
            if self.autosaved() {
                ui.weak("Draft backed up");
            }
        });
        if let Some(undo) = restore {
            self.restore(tab, undo);
        }
        self.roll.shortcuts = shortcuts;
        let song = &self.draft.as_ref().unwrap().song;
        let length = f64::from(song.settings.beats);
        let old_loop = (self.start, self.loop_end);
        let beat = playhead.unwrap_or(self.start);
        let bpm = song
            .tempo_changes
            .iter()
            .rev()
            .find(|t| t.position_beats <= beat)
            .map_or(song.settings.bpm, |t| t.bpm);
        let meter = song.time_signature;
        let bar = meter.bar(beat);
        let position = if bar == 0 {
            "Pickup".into()
        } else {
            format!("Bar {bar}")
        };
        ui.horizontal_wrapped(|ui| {
            let band = tab == Tab::Band;
            let label = if band {
                "▶ Play band"
            } else {
                "▶ Preview song"
            };
            if ui
                .add_enabled(
                    !song.tracks.is_empty(),
                    egui::Button::new(label).selected(playhead.is_some()),
                )
                .on_hover_text("Space plays or stops the preview")
                .clicked()
            {
                action = if band {
                    Action::Band(None)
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
            ui.separator();
            ui.monospace(format!(
                "{bpm:.1} BPM  {}/{}",
                meter.numerator, meter.denominator
            ));
            ui.colored_label(
                ACCENT,
                egui::RichText::new(format!("{position} · Beat {beat:.2}")).monospace(),
            );
            ui.separator();
            ui.add(
                egui::DragValue::new(&mut self.start)
                    .prefix("From beat ")
                    .speed(0.25)
                    .range(0.0..=length - 0.01),
            );
            let mut looping = self.loop_end.is_some();
            if ui.checkbox(&mut looping, "Loop to").changed() {
                self.loop_end = looping.then_some((self.start + 4.).min(length));
            }
            if let Some(end) = &mut self.loop_end {
                ui.add(
                    egui::DragValue::new(end)
                        .speed(0.25)
                        .range((self.start + 0.01).min(length)..=length),
                );
            }
            if tab == Tab::Character && ui.button("Edit song").clicked() {
                action = Action::EditSong;
            }
        });
        if old_loop != (self.start, self.loop_end)
            && playhead.is_some()
            && matches!(action, Action::None)
        {
            action = self.playing.clone().unwrap_or(Action::Song(false));
        }

        if let Err(err) = self.act(action, output, rate) {
            self.error = err;
        }
        restore.is_some()
    }

    pub(super) fn act(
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
                drums::hit(
                    self.workspace.kit.as_ref().ok_or("Missing character kit")?,
                    *r,
                    pitch,
                    velocity,
                )
            } else {
                Action::note(
                    self.character
                        .profile
                        .instruments
                        .sound(slot.kind, song.tracks[self.track].resolved_role(slot.kind)),
                    pitch,
                    1.,
                    velocity,
                    0.35,
                )
            }
        } else {
            action
        };
        let playback = matches!(
            action,
            Action::Song(_) | Action::Band(_) | Action::DesignTrack(_)
        )
        .then(|| action.clone());
        let mut sound = match action {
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
            Action::Note(settings, pitch, gain, velocity, duration) => {
                Preview::note(*settings, pitch, gain, velocity, duration, rate)
            }
            Action::DesignTrack(id) => {
                let settings = self.audition_sound(draft)?;
                Preview::design_track(song, id, settings, rate, self.start)?
            }
            Action::DesignNote(pitch, velocity, duration) => {
                let settings = self.audition_sound(draft)?;
                if settings.phrase.is_some() {
                    Preview::phrase(
                        settings,
                        pitch,
                        velocity,
                        duration,
                        rate,
                        Some(self.designer.step),
                    )
                } else {
                    Preview::design_note(settings, pitch, velocity, duration, rate)
                }
            }
            Action::DesignPhrase(pitch, velocity, duration) => Preview::phrase(
                self.audition_sound(draft)?,
                pitch,
                velocity,
                duration,
                rate,
                None,
            ),
            Action::Song(solo) => {
                let set = self.character.profile.instruments;
                let single;
                let source = if solo {
                    single = preview::solo_song(
                        song,
                        song.tracks.get(self.track).ok_or("Select a track")?.id,
                    )?;
                    &single
                } else {
                    song
                };
                let ids = source.tracks.iter().map(|t| t.id).collect();
                let mut patches = if self.workspace.session_sound {
                    self.mixer_overrides()
                } else {
                    vec![]
                };
                if self.designer.linked_preview || self.designer.monitor.active() {
                    patches.extend(self.preview_patches(draft, self.audition_sound(draft)?));
                }
                Preview::arrangement(
                    source,
                    rate,
                    self.start,
                    &[(ids, set)],
                    &patches,
                    self.workspace.edited_kit(),
                )?
            }
            Action::EditVoice(role) => {
                Self::stop(output);
                self.workspace.role = role;
                self.workspace.session_sound = false;
                self.navigate = Some(Tab::Sound);
                return Ok(());
            }
            Action::EditSong => {
                Self::stop(output);
                self.navigate = Some(Tab::Song);
                return Ok(());
            }
            Action::EditKit => {
                Self::stop(output);
                self.workspace.song_mapping = false;
                self.navigate = Some(Tab::Drums);
                return Ok(());
            }
            Action::EditCharacter => {
                Self::stop(output);
                self.character.profile = self.band.selected().clone();
                self.workspace.saved = Some(self.character.profile.clone());
                self.workspace
                    .set_kit(self.character.profile.instruments.drums);
                self.navigate = Some(Tab::Character);
                return Ok(());
            }
            Action::ApplyCharacter => {
                Self::stop(output);
                self.checkpoint(Tab::Band);
                self.band.apply(self.character.profile.clone());
                self.record(Tab::Band);
                self.navigate = Some(Tab::Band);
                return Ok(());
            }
            Action::Band(solo) => {
                Preview::song(song, rate, self.start, &self.band.players(solo), &[])?
            }
            Action::Key(..) => unreachable!(),
        };
        self.error.clear();
        sound.set_region(self.loop_end.map(|end| (self.start, end)));
        output
            .ok_or("Audio output unavailable")?
            .preview(Some(sound))?;
        if playback.is_some() {
            self.playing = playback;
        }
        Ok(())
    }
}
