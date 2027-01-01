//! Fixed editor controls and preview actions shared across character tools.
use super::*;
impl Editor {
    pub fn start_beat(&self) -> f64 {
        self.start
    }

    pub fn play_label(&self, tab: Tab) -> &'static str {
        match self.playing {
            Some(Action::Song(true) | Action::DesignTrack(_)) => "Track",
            Some(Action::Band) if self.band.has_solos() => "Band · Solo",
            Some(Action::Band) => "Band",
            Some(Action::Song(false)) => "Song",
            _ if tab == Tab::Band || self.editing_player => "Band",
            _ => "Song",
        }
    }

    pub fn play(&mut self, tab: Tab, output: Option<&AudioOutput>, rate: u32) {
        let action = if tab == Tab::Band || self.editing_player {
            Action::Band
        } else {
            Action::Song(false)
        };
        if let Err(e) = self.act(action, output, rate) {
            self.error = e;
        }
    }

    pub fn stop_transport(&mut self, output: Option<&AudioOutput>) {
        self.playing = None;
        Self::stop(output);
    }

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
        self.recovery_ui(ui, output, tab, rate);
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
            });
        }
        let old_loop = (self.start, self.loop_end);
        ui.horizontal_wrapped(|ui| {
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
            let song = &self.draft.as_ref().unwrap().song;
            let length = f64::from(song.settings.beats);
            if self.editing_player {
                ui.weak(format!("Player {} · draft", self.band.player_number()));
                if ui.button("Solo character").clicked() {
                    action = Action::SoloCharacter;
                }
            }
            if tab == Tab::Song && ui.button("▶ Track").clicked() {
                action = Action::Song(true);
            }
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
        if let Some(undo) = restore {
            self.restore(tab, undo);
        }
        self.roll.shortcuts = shortcuts;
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

    /// Loading a different score starts its first bar only if playback was active.
    pub fn follow_song_change(&mut self, band: bool, output: Option<&AudioOutput>, rate: u32) {
        if output.and_then(AudioOutput::preview_beat).is_none() {
            return;
        }
        self.refresh_preview = false;
        self.play(if band { Tab::Band } else { Tab::Song }, output, rate);
    }

    fn current_preview(&self, tab: Tab) -> Action {
        if self.editing_player && matches!(self.playing, Some(Action::Band)) {
            return Action::Band;
        }
        match (tab, &self.playing) {
            (Tab::Band, _) => Action::Band,
            (Tab::Sound, Some(Action::DesignTrack(id))) => Action::DesignTrack(*id),
            (_, Some(Action::Song(solo))) => Action::Song(*solo),
            _ => Action::Song(false),
        }
    }

    pub(super) fn act(
        &mut self,
        action: Action,
        output: Option<&AudioOutput>,
        rate: u32,
    ) -> Result<(), String> {
        let running = || output.and_then(AudioOutput::preview_beat).is_some();
        let (action, refresh) = match action {
            Action::UpdateMix { audition } => {
                if matches!(self.playing, Some(Action::Band))
                    && let Some(out) = output
                    && out.preview_beat().is_some()
                {
                    out.set_audible_players(self.band.audible_players());
                    return Ok(());
                }
                if !audition {
                    return Ok(());
                }
                (Action::Band, running())
            }
            Action::SoloCharacter => (Action::Song(false), running()),
            Action::Refresh(tab) if running() => (self.current_preview(tab), true),
            Action::Refresh(_) => return Ok(()),
            action => (action, false),
        };
        let start = if refresh { 0. } else { self.start };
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
            Action::Song(_) | Action::Band | Action::DesignTrack(_)
        )
        .then(|| action.clone());
        let mut sound = match action {
            Action::None => return Ok(()),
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
                Preview::design_track(song, id, settings, rate, start)?
            }
            Action::Audition {
                pitch,
                velocity,
                duration,
                step,
            } => Preview::design(
                self.audition_sound(draft)?,
                pitch,
                velocity,
                duration,
                rate,
                step,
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
                    start,
                    &[(ids, set)],
                    preview::Edits {
                        patches: &patches,
                        kit: self.workspace.edited_kit(),
                        player: None,
                    },
                )?
            }
            Action::EditVoice(role) => {
                self.workspace.role = role;
                self.workspace.session_sound = false;
                self.navigate = Some(Tab::Sound);
                return Ok(());
            }
            Action::EditSong => {
                self.navigate = Some(Tab::Song);
                return Ok(());
            }
            Action::EditKit => {
                self.workspace.song_mapping = false;
                self.navigate = Some(Tab::Drums);
                return Ok(());
            }
            Action::EditCharacter => {
                self.editing_player = true;
                self.refresh_preview = true;
                self.character.profile = self.band.selected().clone();
                self.workspace.saved = Some(self.character.profile.clone());
                self.workspace
                    .set_kit(self.character.profile.instruments.drums);
                self.navigate = Some(Tab::Character);
                return Ok(());
            }
            Action::ApplyCharacter => {
                self.checkpoint(Tab::Band);
                self.band.apply(self.character.profile.clone());
                self.refresh_preview = true;
                self.record(Tab::Band);
                self.navigate = Some(Tab::Band);
                return Ok(());
            }
            Action::Band => {
                self.band.ensure_parts(song)?;
                let mut parts = self.band.players();
                if self.editing_player {
                    let index = self.band.player_number() - 1;
                    parts.get_mut(index).ok_or("Missing band player")?.1 = self.instruments();
                    let patches = if self.designer.linked_preview || self.designer.monitor.active()
                    {
                        self.preview_patches(draft, self.audition_sound(draft)?)
                    } else {
                        vec![]
                    };
                    Preview::arrangement(
                        song,
                        rate,
                        start,
                        &parts,
                        preview::Edits {
                            player: Some(index),
                            patches: &patches,
                            kit: self.workspace.edited_kit(),
                        },
                    )?
                } else {
                    Preview::song(song, rate, start, &parts, &[])?
                }
            }
            Action::Key(..)
            | Action::Refresh(_)
            | Action::UpdateMix { .. }
            | Action::SoloCharacter => unreachable!(),
        };
        self.error.clear();
        if matches!(playback, Some(Action::Band)) {
            sound.set_audible_players(self.band.audible_players(), false);
        }
        sound.set_region(self.loop_end.map(|end| (self.start, end)));
        let out = output.ok_or("Audio output unavailable")?;
        if refresh {
            out.refresh_preview(sound);
        } else {
            out.preview(Some(sound))?;
        }
        if playback.is_some() {
            self.playing = playback;
        }
        Ok(())
    }
}
