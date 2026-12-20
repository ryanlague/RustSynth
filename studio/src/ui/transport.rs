//! One transport for the active editor preview or Mixer session.
use super::*;

impl SynthApp {
    pub(super) fn transport(&mut self, ui: &mut egui::Ui) {
        let preview = self
            .audio_output
            .as_ref()
            .and_then(|out| out.preview_beat());
        let running = preview.is_some() || self.loop_status.state != LoopState::Stopped;
        let editing = matches!(self.page, Page::Edit(_));
        let (beat, settings, meter, changes) = if let Some(draft) = &self.editor.draft {
            let song = &draft.song;
            (
                preview.unwrap_or(self.editor.start_beat()),
                song.settings,
                song.time_signature,
                song.tempo_changes.as_slice(),
            )
        } else {
            let seconds =
                self.loop_status.position as f64 / self.loop_status.sample_rate.max(1) as f64;
            (
                preview.unwrap_or_else(|| self.tempo.beat_at(seconds, self.loop_settings.bpm)),
                self.loop_settings,
                self.time_signature,
                self.tempo.changes(),
            )
        };
        let bpm = changes
            .iter()
            .rev()
            .find(|t| t.position_beats <= beat)
            .map_or(settings.bpm, |t| t.bpm);
        let bar = meter.bar(beat);
        let position = if bar == 0 {
            "Pickup".to_owned()
        } else {
            format!("Bar {bar}")
        };
        let label = match self.page {
            Page::Edit(tab) => self.editor.play_label(tab),
            _ if preview.is_some() => "Editor preview",
            _ if self.loop_status.armed => "Armed",
            _ if self.loop_status.state == LoopState::Recording => "Recording",
            _ => "Mixer",
        };
        let playable = if editing {
            self.editor
                .draft
                .as_ref()
                .is_some_and(|d| !d.song.tracks.is_empty())
        } else {
            self.loop_settings.is_valid()
        };
        let space = ui.is_enabled()
            && !ui.ctx().wants_keyboard_input()
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.ctx().memory(|m| m.top_modal_layer().is_none())
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Space));
        let mut play = space && !running && playable;
        let mut stop = space && running;
        let row = ui
            .horizontal_wrapped(|ui| {
                play |= ui
                    .add_enabled(
                        playable && (editing || self.loop_status.state == LoopState::Stopped),
                        egui::Button::new("▶")
                            .min_size(egui::vec2(32., 22.))
                            .fill(egui::Color32::from_rgb(37, 93, 64)),
                    )
                    .on_hover_text("Play from the start marker · Space toggles playback")
                    .clicked();
                stop |= ui
                    .add_enabled(
                        running,
                        egui::Button::new("■").min_size(egui::vec2(32., 22.)),
                    )
                    .on_hover_text("Stop playback")
                    .clicked();
                ui.strong(label);
                if self.audio_output.as_ref().is_some_and(|out| out.limiting()) {
                    ui.colored_label(egui::Color32::LIGHT_RED, "LIMIT")
                        .on_hover_text("The combined output exceeded full scale. Lower the instrument or track levels.");
                }
                ui.separator();
                ui.monospace(format!(
                    "{bpm:.1} BPM   {}/{}",
                    meter.numerator, meter.denominator
                ));
                ui.colored_label(
                    crate::theme::LEVEL,
                    egui::RichText::new(format!("{position} · Beat {beat:.2}")).monospace(),
                );
                if self.live_keys {
                    if ui.available_width() >= 535. {
                        self.keyboard_strip(ui);
                    } else if ui.available_width() >= 130. {
                        self.keys.piano(ui);
                    }
                }
            })
            .response
            .rect;
        let progress = (beat / f64::from(settings.beats.max(1))).clamp(0., 1.) as f32;
        let range = ui.max_rect().x_range();
        ui.painter().hline(
            range.min..=range.min + range.span() * progress,
            row.bottom() + 1.,
            (2., crate::theme::LEVEL),
        );
        if stop {
            self.editor.stop_transport(self.audio_output.as_ref());
            if self.loop_status.state != LoopState::Stopped {
                self.send_event(SynthEvent::StopLoop);
            }
        } else if play {
            if let Page::Edit(tab) = self.page {
                self.editor.play(
                    tab,
                    self.audio_output.as_ref(),
                    self.loop_status.sample_rate,
                );
            } else {
                self.play_loop();
            }
        }
    }
}
