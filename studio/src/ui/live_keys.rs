//! Computer keyboard controls shared by the mixer and all editor pages.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Source {
    Mixer,
    Follow,
    Lock,
}

impl SynthApp {
    fn selected_patch(&self) -> SynthSettings {
        match self.page {
            Page::Edit(tab) => self
                .editor
                .live_sound(tab)
                .unwrap_or_else(|| self.selected_settings()),
            _ => self.selected_settings(),
        }
    }

    pub(super) fn sync_monitor(&mut self) {
        let next = match self.monitor {
            Source::Mixer => None,
            Source::Follow => Some(self.selected_patch()),
            Source::Lock => Some(
                self.monitored
                    .as_deref()
                    .copied()
                    .unwrap_or_else(|| self.selected_patch()),
            ),
        };
        if next.as_ref() == self.monitored.as_deref() {
            return;
        }
        if self.monitored.is_none() && self.keys.held_count() > 0 {
            self.send_event(SynthEvent::AllOff);
        }
        if let Some(out) = &self.audio_output {
            out.monitor_sound(next, self.keys.presses());
        }
        self.monitored = next.map(Box::new);
        if next.is_none() {
            for event in self.keys.presses() {
                self.route_key(event);
            }
        }
    }

    pub(super) fn keyboard_strip(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.weak("Keys");
            for (mode, label, tip) in [
                (
                    Source::Mixer,
                    "Mixer inputs",
                    "Use mixer input routing and recording",
                ),
                (
                    Source::Follow,
                    "Follow",
                    "Play the current editor sound through the preview output",
                ),
                (
                    Source::Lock,
                    "Lock",
                    "Keep this sound while editing other sounds",
                ),
            ] {
                ui.selectable_value(&mut self.monitor, mode, label)
                    .on_hover_text(tip);
            }
            if self.monitor != Source::Mixer {
                let patch = self
                    .monitored
                    .as_deref()
                    .copied()
                    .unwrap_or_else(|| self.selected_patch());
                ui.label(self.editor.sound_name(&patch));
            }
            if self.live_keys {
                self.keys.piano(ui);
            }
        });
    }

    pub(super) fn live_controls(&mut self, ui: &mut egui::Ui) {
        if ui
            .button("Keys…")
            .on_hover_text("Keyboard inputs and mixer sounds")
            .clicked()
        {
            self.show_live_keys = true;
        }
        self.live_toggle(ui);
    }

    fn live_toggle(&mut self, ui: &mut egui::Ui) {
        if ui
            .toggle_value(&mut self.live_keys, "Live")
            .on_hover_text("Play with the computer keyboard on any tab")
            .changed()
            && !self.live_keys
        {
            self.release_all();
        }
    }

    pub(super) fn live_modal(&mut self, ctx: &egui::Context) {
        let modal = egui::Modal::new(egui::Id::new("live_keyboard")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 60.).clamp(240., 520.));
            ui.horizontal(|ui| {
                ui.heading("Live keyboard");
                self.live_toggle(ui);
                if ui.button("Add input").clicked() {
                    self.add_input();
                    self.live_routes_changed = true;
                }
            });
            self.keyboard_strip(ui);
            ui.weak("Upper keys start on A. Lower keys start on Z. Shift raises an octave and Ctrl lowers it.");
            if self.monitor != Source::Mixer {
                ui.weak("Follow and Lock use the preview output. Choose Mixer inputs to play or record the routes below.");
            } else {
                ui.label("Choose the mixer synths each input plays. Select several to layer them.");
            }
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.55).show(ui, |ui| {
                self.input_routes(ui);
                if self.project_error {
                    ui.colored_label(ui.visuals().error_fg_color, &self.project_message);
                }
                ui.separator();
                ui.strong("Mixer sounds");
                ui.weak("Changing a preset also changes mixer tracks using that synth.");
                self.live_presets(ui);
            });
            if ui.button("Done").clicked() {
                ui.close();
            }
        });
        if modal.should_close() {
            self.show_live_keys = false;
        }
    }

    fn live_presets(&mut self, ui: &mut egui::Ui) {
        let mut edit = None;
        for synth in &mut self.synths {
            ui.push_id(synth.id, |ui| {
                ui.horizontal(|ui| {
                    if synth.drum_map.is_empty() {
                        let before = synth.settings;
                        crate::synth_ui::preset_picker(ui, &mut synth.settings);
                        if before != synth.settings {
                            edit = Some((synth.id, synth.settings));
                        }
                    } else {
                        ui.weak("Drum kit");
                    }
                    ui.label(&synth.name);
                });
            });
        }
        if let Some((id, settings)) = edit {
            self.editor.set_live_patch(id, settings);
            self.send_event(SynthEvent::EditSynth {
                id,
                settings: Box::new(settings),
            });
        }
    }

    // Apply the current keyboard routing only to the mixer copy. The editor
    // may have removed a synth or the player may have removed an input.
    pub(super) fn keep_live_routes(&self, song: &mut crate::song::Song) {
        song.inputs = Some(self.inputs.clone());
        song.note_routes = Some(
            self.note_routes
                .iter()
                .copied()
                .filter(|r| song.instrument(r.synth_id).is_some())
                .collect(),
        );
        for track in &mut song.tracks {
            track.input = track
                .input
                .filter(|id| self.inputs.iter().any(|i| i.id == *id));
        }
    }

    pub(super) fn input_routes(&mut self, ui: &mut egui::Ui) {
        let mut edits = Vec::new();
        let mut routes = Vec::new();
        let mut delete = None;
        for input in &mut self.inputs {
            ui.push_id(("input", input.id), |ui| {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        self.live_routes_changed |= ui
                            .add(egui::TextEdit::singleline(&mut input.name).desired_width(95.0))
                            .changed();
                        let old = input.kind;
                        egui::ComboBox::from_id_salt("input_kind")
                            .selected_text(input.kind.name())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut input.kind,
                                    InputKind::UpperKeys,
                                    "Upper Keys",
                                );
                                ui.selectable_value(
                                    &mut input.kind,
                                    InputKind::LowerKeys,
                                    "Lower Keys",
                                );
                            });
                        if old != input.kind {
                            edits.push((input.id, input.kind));
                        }
                        if ui.small_button("Remove input").clicked() {
                            delete = Some(input.id);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("To synths");
                        for synth in &self.synths {
                            let mut enabled = self
                                .note_routes
                                .iter()
                                .any(|r| r.input == input.id && r.synth_id == synth.id);
                            if ui.checkbox(&mut enabled, &synth.name).changed() {
                                routes.push((input.id, synth.id, enabled));
                            }
                        }
                        if !self.note_routes.iter().any(|route| route.input == input.id) {
                            ui.weak("Disconnected");
                        }
                    });
                });
            });
        }
        self.live_routes_changed |= !edits.is_empty() || !routes.is_empty() || delete.is_some();
        for (id, kind) in edits {
            self.send_event(SynthEvent::ConfigureInput { id, kind });
        }
        for (input, synth, enabled) in routes {
            self.set_note_route(input, synth, enabled);
        }
        if let Some(id) = delete {
            self.remove_input(id);
        }
        if let Some(error) = self.loop_status.routing_error {
            ui.colored_label(ui.visuals().error_fg_color, error.message());
        }
    }
}
