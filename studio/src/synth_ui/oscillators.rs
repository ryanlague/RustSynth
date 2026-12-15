//! Oscillator cards shared by sound, drum and mixer editors.
use super::monitor::Audibility;
use super::{LayerMonitor, LayerScopes, SynthSettings, WAVEFORM_SHORTCUTS, Waveform};
use crate::{config, layer_scopes::Traces};
use eframe::egui::{self, Color32};
use rust_synth_engine::oscillator::{
    HarmonicStretch, OscillatorBank, OscillatorMix, OscillatorSettings, StringCount,
};

fn accent(waveform: Waveform) -> Color32 {
    match waveform {
        Waveform::Sine => Color32::from_rgb(101, 222, 193),
        Waveform::Triangle => Color32::from_rgb(122, 192, 255),
        Waveform::Square => Color32::from_rgb(195, 159, 255),
        Waveform::Sawtooth => Color32::from_rgb(255, 181, 100),
        Waveform::WhiteNoise => Color32::from_rgb(209, 219, 232),
        Waveform::FilteredNoise => Color32::from_rgb(199, 224, 118),
        Waveform::Kick => Color32::from_rgb(255, 137, 148),
    }
}

fn layer_summary(bank: &OscillatorBank) -> String {
    WAVEFORM_SHORTCUTS
        .iter()
        .filter_map(|(_, wave)| {
            let count = bank
                .active()
                .iter()
                .filter(|layer| layer.waveform == *wave)
                .count();
            (count > 0).then(|| format!("{count} × {}", wave.name()))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Shared by the character editors and live mixer cards.
pub(crate) fn oscillators(
    ui: &mut egui::Ui,
    patch: &mut SynthSettings,
    monitor: Option<&mut LayerMonitor>,
    scopes: Option<&LayerScopes>,
    source: Option<u8>,
) {
    let bank = &mut patch.oscillators;
    let id = ui.make_persistent_id("oscillator_panel");
    let state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
    let open = state.is_open();
    let mut clicked = false;
    let mut header = state.show_header(ui, |ui| {
        let title = if open {
            "Oscillators".to_owned()
        } else {
            layer_summary(bank)
        };
        clicked = ui
            .add(egui::Label::new(egui::RichText::new(title).strong()).sense(egui::Sense::click()))
            .on_hover_text("Expand or collapse oscillators")
            .clicked();
    });
    if clicked {
        header.toggle();
    }
    header.body_unindented(|ui| {
        let traces = scopes.map(|scopes| {
            let audible = monitor
                .as_deref()
                .map_or(patch.oscillators, |m| m.preview(*patch).oscillators);
            scopes.snapshot(ui.ctx().cumulative_pass_nr(), source, audible)
        });
        oscillator_controls(ui, &mut patch.oscillators, monitor, traces.as_ref());
    });
}

/// Display preferences belong to this panel, independent of the sound or monitor.
#[derive(Clone, Default)]
struct PanelView {
    compact: bool,
    exceptions: [bool; config::MAX_OSCILLATORS],
    fixed_scale: bool,
}

impl PanelView {
    fn folded(&self, index: usize) -> bool {
        self.compact ^ self.exceptions[index]
    }

    fn remove(&mut self, index: usize) {
        self.exceptions[index..].rotate_left(1);
        self.exceptions[config::MAX_OSCILLATORS - 1] = false;
    }
}

fn oscillator_controls(
    ui: &mut egui::Ui,
    bank: &mut OscillatorBank,
    mut monitor: Option<&mut LayerMonitor>,
    traces: Option<&Traces>,
) {
    let count = bank.active().len();
    let view_id = ui.make_persistent_id("oscillator_view");
    let mut view = ui
        .data(|d| d.get_temp::<PanelView>(view_id))
        .unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                count < config::MAX_OSCILLATORS,
                egui::Button::new("+ Oscillator").small(),
            )
            .on_disabled_hover_text(format!(
                "Limit of {} oscillators per voice",
                config::MAX_OSCILLATORS
            ))
            .clicked()
        {
            let waveform = bank.active()[count - 1].waveform;
            bank.add(OscillatorSettings {
                waveform,
                level: 40.,
                detune_cents: 7,
                ..Default::default()
            })
            .expect("available oscillator slot");
        }
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!("{count} / {}", config::MAX_OSCILLATORS)).weak(),
            )
            .extend(),
        );
        if ui
            .toggle_value(&mut view.compact, "Compact")
            .on_hover_text("Switch all oscillators between compact and detailed cards")
            .changed()
        {
            view.exceptions.fill(false);
        }
        if let Some(m) = monitor.as_deref_mut()
            && ui
                .add_enabled(m.active(), egui::Button::new("Clear S/M").small())
                .clicked()
        {
            *m = LayerMonitor::default();
        }
        ui.allocate_ui_with_layout(
            egui::vec2(222., 42.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 5.;
                mix_controls(ui, &mut bank.mix);
            },
        );
        ui.allocate_ui_with_layout(
            egui::vec2(120., 42.),
            egui::Layout::top_down_justified(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                stretch_controls(ui, &mut bank.mix.harmonic_stretch);
                string_controls(ui, &mut bank.mix.string_count);
            },
        );
        let mut auto_zoom = !view.fixed_scale;
        if traces.is_some()
            && ui
                .checkbox(&mut auto_zoom, "Scope auto zoom")
                .on_hover_text(
                    "Enlarge quiet traces. Turn off to compare all oscillator levels on one scale.",
                )
                .changed()
        {
            view.fixed_scale = !auto_zoom;
        }
    });
    if ui.available_width() >= 560. {
        ui.add_space(5.);
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .id_salt("oscillator_layers")
        .max_height(if ui.available_width() < 300. {
            256.
        } else {
            (ui.ctx().content_rect().height() * 0.44).clamp(320., 520.)
        })
        .show(ui, |ui| {
            layer_controls(ui, bank, monitor, traces, &mut view);
        });
    ui.data_mut(|d| d.insert_temp(view_id, view));
}

fn layer_controls(
    ui: &mut egui::Ui,
    bank: &mut OscillatorBank,
    mut monitor: Option<&mut LayerMonitor>,
    traces: Option<&Traces>,
    view: &mut PanelView,
) {
    let count = bank.active().len();
    let mut remove = None;
    for (i, layer) in bank.active_mut().iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            let card = LayerCard {
                index: i,
                compact: view.folded(i),
                traces,
                auto_zoom: !view.fixed_scale,
                removable: count > 1,
            };
            if card.show(ui, layer, monitor.as_deref_mut(), &mut view.exceptions[i]) {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        bank.remove(i).expect("removable oscillator");
        view.remove(i);
        if let Some(m) = monitor {
            m.remove(i);
        }
    }
}

struct LayerCard<'a> {
    index: usize,
    compact: bool,
    traces: Option<&'a Traces>,
    auto_zoom: bool,
    removable: bool,
}

impl LayerCard<'_> {
    fn show(
        &self,
        ui: &mut egui::Ui,
        layer: &mut OscillatorSettings,
        monitor: Option<&mut LayerMonitor>,
        exception: &mut bool,
    ) -> bool {
        let state = monitor
            .as_deref()
            .map(|m| m.audibility(self.index))
            .unwrap_or_default();
        let (fill, border) = match state {
            Audibility::Normal => (Color32::from_rgb(41, 46, 54), Color32::from_rgb(60, 67, 78)),
            Audibility::Solo => (
                Color32::from_rgb(60, 51, 34),
                Color32::from_rgb(248, 192, 102),
            ),
            Audibility::Muted => (Color32::from_rgb(32, 36, 42), Color32::from_rgb(47, 53, 60)),
        };
        let dim = state == Audibility::Muted;
        if self.index > 0 && !self.compact {
            ui.add_space(4.);
        }
        let card = egui::Frame::new()
            .fill(fill)
            .stroke(egui::Stroke::new(1_f32, border))
            .inner_margin(egui::Margin::symmetric(8, if self.compact { 3 } else { 8 }))
            .corner_radius(7.)
            .show(ui, |ui| self.controls(ui, layer, monitor, exception, dim));
        let rect = card.response.rect;
        let color = accent(layer.waveform).gamma_multiply(if dim { 0.45 } else { 1. });
        ui.painter().vline(
            rect.left() + 2.,
            rect.top() + 8. ..=rect.bottom() - 8.,
            egui::Stroke::new(2_f32, color),
        );
        card.inner
    }

    fn controls(
        &self,
        ui: &mut egui::Ui,
        layer: &mut OscillatorSettings,
        monitor: Option<&mut LayerMonitor>,
        exception: &mut bool,
        dim: bool,
    ) -> bool {
        let width = ui.available_width();
        ui.set_min_width(width);
        ui.spacing_mut().item_spacing = if width < 300. {
            egui::vec2(3., 4.)
        } else {
            egui::vec2(6., 6.)
        };
        let layout = CardLayout::new(
            width,
            self.traces.is_some(),
            monitor.is_some(),
            self.compact,
        );
        let opacity = ui.opacity();
        if dim {
            ui.multiply_opacity(0.55);
        }
        let row = ui.allocate_ui_with_layout(
            egui::vec2(width, layout.height(ui)),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                self.header(ui, layer, &layout, monitor.is_some(), exception);
                // Keep the monitoring buttons readable even on a silent layer.
                ui.set_opacity(opacity);
                self.actions(ui, monitor)
            },
        );
        if self.compact && !layout.level_inline {
            ui.horizontal(|ui| {
                level(ui, layer);
                if self.traces.is_some() {
                    ui.allocate_ui(
                        egui::vec2(ui.available_width(), Traces::COMPACT_HEIGHT),
                        |ui| self.scope(ui, layer),
                    );
                }
            });
        } else if !layout.scope_inline {
            self.scope(ui, layer);
        }
        if !self.compact && layout.inline < GROUPS.len() {
            ui.horizontal_wrapped(|ui| {
                for group in &GROUPS[layout.inline..] {
                    group.show(ui, layer);
                }
            });
        }
        row.inner
    }

    fn header(
        &self,
        ui: &mut egui::Ui,
        layer: &mut OscillatorSettings,
        layout: &CardLayout,
        has_monitor: bool,
        exception: &mut bool,
    ) {
        let arrow = if self.compact { "▶" } else { "▼" };
        let text = egui::RichText::new(format!("{arrow} {}", self.index + 1))
            .monospace()
            .strong()
            .color(accent(layer.waveform));
        if ui
            .add_sized([38., 22.], egui::Button::new(text).frame(false))
            .on_hover_text(if self.compact {
                "Show oscillator details"
            } else {
                "Collapse oscillator"
            })
            .clicked()
        {
            *exception = !*exception;
        }
        if !has_monitor && !self.compact {
            ui.small("Waveform");
        }
        waveform_selector(ui, &mut layer.waveform);
        if layout.scope_inline {
            ui.allocate_ui(egui::vec2(layout.scope_width, layout.height(ui)), |ui| {
                self.scope(ui, layer)
            });
        }
        if self.compact {
            if layout.level_inline {
                level(ui, layer);
            }
        } else {
            for group in &GROUPS[..layout.inline] {
                group.show(ui, layer);
            }
        }
    }

    fn scope(&self, ui: &mut egui::Ui, layer: &OscillatorSettings) {
        if let Some(traces) = self.traces {
            traces.show(
                ui,
                self.index,
                self.auto_zoom,
                accent(layer.waveform),
                self.compact,
            );
        }
    }

    fn actions(&self, ui: &mut egui::Ui, monitor: Option<&mut LayerMonitor>) -> bool {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let remove = self.removable
                && ui
                    .small_button("×")
                    .on_hover_text(format!("Remove oscillator {}", self.index + 1))
                    .clicked();
            if let Some(m) = monitor {
                m.buttons(ui, self.index);
            }
            remove
        })
        .inner
    }
}

/// Keep related fields together when the card wraps onto another line.
struct CardLayout {
    inline: usize,
    scope_inline: bool,
    level_inline: bool,
    scope_width: f32,
}

impl CardLayout {
    fn new(width: f32, scopes: bool, monitor: bool, compact: bool) -> Self {
        let header = if monitor {
            266.
        } else if compact {
            204.
        } else {
            270.
        };
        let mut available = width - header;
        let level_inline = compact && available >= 74.;
        if level_inline {
            available -= 74.;
        }
        let min_scope = if !scopes {
            0.
        } else if compact {
            134.
        } else {
            210.
        };
        let scope_inline = scopes && available >= min_scope;
        let mut inline = 0;
        if !compact {
            for group in GROUPS {
                let space = group.width() + 6.;
                if available < min_scope + space {
                    break;
                }
                available -= space;
                inline += 1;
            }
        }
        Self {
            inline,
            scope_inline,
            level_inline,
            scope_width: available.min(if compact { 560. } else { 360. }),
        }
    }

    fn height(&self, ui: &egui::Ui) -> f32 {
        if self.level_inline {
            Traces::COMPACT_HEIGHT
        } else if self.scope_inline || self.inline > 0 {
            Traces::ROW_HEIGHT
        } else {
            ui.spacing().interact_size.y
        }
    }
}

enum Group {
    Amplitude,
    Dynamics,
    Tuning,
}
const GROUPS: [Group; 3] = [Group::Amplitude, Group::Dynamics, Group::Tuning];

impl Group {
    fn width(&self) -> f32 {
        match self {
            Self::Amplitude => 182.,
            Self::Dynamics => 152.,
            Self::Tuning => 314.,
        }
    }

    fn show(&self, ui: &mut egui::Ui, layer: &mut OscillatorSettings) {
        let (title, controls): (&str, fn(&mut egui::Ui, &mut OscillatorSettings)) = match self {
            Self::Amplitude => ("AMPLITUDE", amplitude),
            Self::Dynamics => ("DYNAMICS", dynamics),
            Self::Tuning => ("TUNING", tuning),
        };
        let width = self.width().min(ui.max_rect().width());
        ui.allocate_ui_with_layout(
            egui::vec2(width, Traces::ROW_HEIGHT),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(33, 38, 45))
                    .corner_radius(5.)
                    .inner_margin(5.)
                    .show(ui, |ui| {
                        ui.set_width(width - 10.);
                        ui.spacing_mut().item_spacing = egui::vec2(4., 3.);
                        ui.label(
                            egui::RichText::new(title)
                                .size(10.)
                                .strong()
                                .color(Color32::from_rgb(179, 197, 217)),
                        );
                        ui.horizontal_wrapped(|ui| controls(ui, layer));
                    });
            },
        );
    }
}

fn waveform_selector(ui: &mut egui::Ui, waveform: &mut Waveform) {
    egui::ComboBox::from_id_salt("waveform")
        .width(110.)
        .selected_text(egui::RichText::new(waveform.name()).color(accent(*waveform)))
        .show_ui(ui, |ui| {
            for (_, wave) in WAVEFORM_SHORTCUTS {
                ui.selectable_value(
                    waveform,
                    wave,
                    egui::RichText::new(wave.name()).color(accent(wave)),
                );
            }
        });
}

fn field(ui: &mut egui::Ui, label: &str, width: f32, value: egui::DragValue<'_>, help: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, 42.),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ui.spacing_mut().button_padding.x = 3.;
            let caption = ui.add_sized(
                [width, 14.],
                egui::Label::new(
                    egui::RichText::new(label)
                        .size(11.)
                        .color(Color32::from_rgb(164, 175, 189)),
                ),
            );
            ui.visuals_mut().override_text_color = Some(Color32::from_rgb(241, 245, 250));
            ui.style_mut().drag_value_text_style = egui::TextStyle::Monospace;
            ui.add_sized([width, 25.], value)
                .labelled_by(caption.id)
                .on_hover_text(help);
            caption.on_hover_text(help);
        },
    );
}

fn level(ui: &mut egui::Ui, layer: &mut OscillatorSettings) {
    let level = egui::DragValue::new(&mut layer.level)
        .range(0.0..=OscillatorSettings::MAX_LEVEL)
        .speed(0.1)
        .suffix("%");
    field(
        ui,
        "Level",
        68.,
        level,
        "Above 100% combined, all levels scale down together.",
    );
}

fn amplitude(ui: &mut egui::Ui, layer: &mut OscillatorSettings) {
    level(ui, layer);
    let tracking = egui::DragValue::new(&mut layer.key_track_db_per_octave)
        .range(-OscillatorSettings::MAX_KEY_TRACK..=OscillatorSettings::MAX_KEY_TRACK)
        .speed(0.1)
        .min_decimals(1)
        .max_decimals(2)
        .suffix(" dB/oct");
    field(
        ui,
        "Key tracking",
        100.,
        tracking,
        "Level change per octave from middle C. Positive favors high notes, negative favors low notes.",
    );
}

fn dynamics(ui: &mut egui::Ui, layer: &mut OscillatorSettings) {
    let velocity = egui::DragValue::new(&mut layer.velocity_sensitivity)
        .range(0.0..=100.)
        .speed(1.)
        .suffix("%");
    field(
        ui,
        "Velocity",
        68.,
        velocity,
        "Extra soft-note attenuation. 0% follows note volume alone. 100% scales this layer by velocity again.",
    );
    let damping = egui::DragValue::new(&mut layer.damping)
        .range(0.0..=OscillatorSettings::MAX_DAMPING)
        .speed(0.01);
    field(
        ui,
        "Damping",
        70.,
        damping,
        "Fades just this layer. At 1, its level falls to 25% in one second. Zero disables damping.",
    );
}

fn tuning(ui: &mut egui::Ui, layer: &mut OscillatorSettings) {
    let harmonic = egui::DragValue::new(&mut layer.harmonic)
        .range(1..=OscillatorSettings::MAX_HARMONIC)
        .prefix("×");
    field(
        ui,
        "Harmonic",
        66.,
        harmonic,
        "Harmonic multiplier. ×2 is an octave up.",
    );
    let octave = egui::DragValue::new(&mut layer.octave)
        .range(config::MIN_OCTAVE_SHIFT..=config::MAX_OCTAVE_SHIFT);
    field(ui, "Octave", 58., octave, "Octaves relative to the patch");
    let cents = egui::DragValue::new(&mut layer.detune_cents)
        .range(-OscillatorSettings::MAX_DETUNE..=OscillatorSettings::MAX_DETUNE)
        .suffix(" ct");
    field(
        ui,
        "Detune",
        70.,
        cents,
        "Fine tuning in cents. 100 cents = one semitone.",
    );
    let offset = egui::DragValue::new(&mut layer.offset_hz)
        .range(-OscillatorSettings::MAX_OFFSET..=OscillatorSettings::MAX_OFFSET)
        .speed(0.01)
        .suffix(" Hz");
    field(
        ui,
        "Offset",
        98.,
        offset,
        "Fixed frequency offset after tuning. A small difference creates beating.",
    );
}

fn stretch_controls(ui: &mut egui::Ui, stretch: &mut HarmonicStretch) {
    let button = ui
        .add(egui::Button::new("Harmonic stretch").selected(*stretch != HarmonicStretch::default()))
        .on_hover_text("Adjust how much upper harmonics sharpen across the keyboard.");
    egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(230.);
            ui.strong("String stiffness (ppm)");
            ui.label("Higher values sharpen upper harmonics. The fundamental stays in tune.");
            ui.horizontal(|ui| {
                for (label, value) in [
                    ("Bass · C2", &mut stretch.bass),
                    ("Middle · C4", &mut stretch.middle),
                    ("Treble · C6", &mut stretch.treble),
                ] {
                    field(ui, label, 70., egui::DragValue::new(value)
                        .range(0..=HarmonicStretch::MAX_PPM),
                        "Stiffness in parts per million. Notes between keys blend the two nearest values.");
                }
            });
            if ui.small_button("Reset to zero").clicked() {
                *stretch = HarmonicStretch::default();
            }
        });
}

fn string_controls(ui: &mut egui::Ui, strings: &mut Option<StringCount>) {
    let button = ui
        .add(egui::Button::new("String count").selected(strings.is_some()))
        .on_hover_text("Fade extra unison strings in as you play higher notes.");
    egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(260.);
            let mut enabled = strings.is_some();
            if ui.checkbox(&mut enabled, "Vary string count by pitch").changed() {
                *strings = enabled.then(StringCount::default);
            }
            ui.label("Uses up to three ×1 pitched layers in the same octave, starting with the first. Lower notes shift level to the first string.");
            if let Some(keys) = strings {
                ui.label(format!("Each extra string fades in over {} semitones up to its selected key.", StringCount::FADE_SEMITONES));
                string_key(ui, "Second", &mut keys.second_key, 0..=keys.third_key);
                string_key(ui, "Third", &mut keys.third_key, keys.second_key..=crate::constants::MIDI_MAX_PITCH);
            }
        });
}

fn string_key(ui: &mut egui::Ui, label: &str, key: &mut u8, range: std::ops::RangeInclusive<u8>) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::Slider::new(key, range).show_value(false));
        ui.monospace(format!("{} ({key})", super::note_name(*key)));
    });
}

fn mix_controls(ui: &mut egui::Ui, mix: &mut OscillatorMix) {
    let gain = egui::DragValue::new(&mut mix.gain)
        .range(0.0..=OscillatorMix::MAX_GAIN)
        .speed(0.01)
        .prefix("×")
        .max_decimals(5);
    field(
        ui,
        "Gain",
        80.,
        gain,
        "Boost or trim the normalized oscillator mix. Values above 1 can clip.",
    );
    let decay = egui::DragValue::new(&mut mix.decay)
        .range(0.0..=OscillatorMix::MAX_DECAY)
        .speed(0.01);
    field(
        ui,
        "Fade",
        66.,
        decay,
        "Exponential decay per second while a note rings. Zero keeps the full level.",
    );
    let treble = egui::DragValue::new(&mut mix.decay_per_khz)
        .range(0.0..=OscillatorMix::MAX_DECAY)
        .speed(0.01);
    field(
        ui,
        "Treble",
        66.,
        treble,
        "Extra decay per kHz of note pitch. Higher notes fade faster.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collapsed_summary_groups_waveforms() {
        let mut bank = OscillatorBank::from(Waveform::Triangle);
        bank.add(OscillatorSettings::default()).unwrap();
        bank.add(OscillatorSettings::default()).unwrap();
        assert_eq!(layer_summary(&bank), "2 × Sine · 1 × Triangle");
    }
}
