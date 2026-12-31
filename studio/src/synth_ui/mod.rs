//! One synth front-panel card; all settings stay visible independently of selection.
pub(crate) mod envelope;
pub(crate) mod knob;
mod monitor;
mod oscillators;
use crate::{
    config,
    input::{InputConfig, NoteRoute},
    instrument::{DrumRange, Instrument},
    layer_scopes::LayerScopes,
    live_engine::SynthSettings,
    presets::{InstrumentKind, synth_presets},
    synth::VoiceMode,
    waveform::Waveform,
};
use eframe::egui;
pub(crate) use monitor::LayerMonitor;
pub(crate) use oscillators::oscillators;

pub(crate) fn body_resonance(ui: &mut egui::Ui, amount: &mut u8) {
    ui.add(
        egui::Slider::new(amount, 0..=100)
            .text("Body resonance")
            .suffix("%"),
    )
    .on_hover_text(
        "All voices excite a shared resonant body after the tone filter. Zero bypasses it.",
    );
}

pub(crate) fn note_name(key: u8) -> String {
    let names = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!("{}{}", names[(key % 12) as usize], i16::from(key) / 12 - 1)
}

pub(crate) const WAVEFORM_SHORTCUTS: [(egui::Key, Waveform); 7] = [
    (egui::Key::Num1, Waveform::Sine),
    (egui::Key::Num2, Waveform::Triangle),
    (egui::Key::Num3, Waveform::Square),
    (egui::Key::Num4, Waveform::Sawtooth),
    (egui::Key::Num5, Waveform::WhiteNoise),
    (egui::Key::Num6, Waveform::FilteredNoise),
    (egui::Key::Num7, Waveform::Kick),
];

pub(crate) struct NamedSynth {
    pub id: u8,
    pub name: String,
    pub kind: InstrumentKind,
    pub drum_map: Vec<DrumRange>,
    pub settings: SynthSettings,
}

impl NamedSynth {
    pub fn project_instrument(&self) -> Instrument {
        Instrument {
            id: self.id,
            name: self.name.clone(),
            kind: self.kind,
            drum_map: self.drum_map.clone(),
        }
    }
}

impl From<Instrument> for NamedSynth {
    fn from(slot: Instrument) -> Self {
        Self {
            id: slot.id,
            name: slot.name,
            kind: slot.kind,
            drum_map: slot.drum_map,
            settings: slot.kind.preset().settings,
        }
    }
}

pub(crate) fn preset_picker(ui: &mut egui::Ui, sound: &mut SynthSettings) {
    let presets = synth_presets();
    let name = presets
        .iter()
        .find(|p| p.settings == *sound)
        .map_or("Custom", |p| p.name.as_str());
    egui::ComboBox::from_id_salt("preset")
        .width(128.)
        .selected_text(name)
        .show_ui(ui, |ui| {
            for preset in presets {
                if ui
                    .selectable_label(preset.settings == *sound, preset.name)
                    .on_hover_text(preset.description)
                    .clicked()
                {
                    *sound = preset.settings;
                }
            }
        });
}

pub(crate) fn card(
    ui: &mut egui::Ui,
    synth: &mut NamedSynth,
    inputs: &[InputConfig],
    routes: &[NoteRoute],
    selected: bool,
    samples: &[f32],
    scopes: Option<&LayerScopes>,
) -> bool {
    let mut select = false;
    let accent = egui::Color32::from_rgb(223, 184, 93);
    egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(34,31,28))
        .stroke(egui::Stroke::new(if selected {2.0_f32}else{1.0_f32},if selected {accent}else{egui::Color32::from_gray(65)}))
        .show(ui,|ui| {
            ui.vertical(|ui| {
                ui.set_width(244.0);ui.set_max_width(244.0);
                ui.visuals_mut().selection.bg_fill=accent.gamma_multiply(0.5);
                if ui.selectable_label(selected,egui::RichText::new(format!("Synth {}",synth.id)).strong()).on_hover_text("Select for waveform shortcuts and new-track defaults; this does not change note routing").clicked() {select=true;}
                ui.add(egui::TextEdit::singleline(&mut synth.name).desired_width(244.0));
                let connected=inputs.iter().filter(|input|routes.iter().any(|route|route.input==input.id && route.synth_id==synth.id))
                    .map(|input|format!("{} ({})",input.name,input.kind.name())).collect::<Vec<_>>();
                ui.allocate_ui_with_layout(egui::vec2(244.0,56.0),egui::Layout::top_down(egui::Align::Min),|ui| {
                    ui.set_min_height(56.0);
                    ui.label(format!("Inputs: {}",if connected.is_empty(){"None".into()}else{connected.join(", ")}));
                });
                ui.small("Live waveform · synth + linked tracks");
                crate::scope_ui::ScopeView::new(config::SCOPE_DISPLAY_GAIN,config::SYNTH_SCOPE_HEIGHT).show(ui,samples);
                ui.separator();
                if !synth.drum_map.is_empty() {
                    ui.strong("Drum kit");
                    for range in &synth.drum_map {
                        if range.first == range.last {
                            ui.label(format!("{} · {}", range.first, range.kind.preset().name));
                        } else {
                            ui.label(format!("{}–{} · {}", range.first, range.last, range.kind.preset().name));
                        }
                    }
                    return;
                }
                egui::ComboBox::from_id_salt("instrument_kind").height(340.0)
                    .selected_text(format!("Instrument · {}", synth.kind.preset().name))
                    .show_ui(ui, |ui| {
                        for preset in synth_presets() {
                            if ui.selectable_value(&mut synth.kind, preset.instrument, preset.name).changed() {
                                synth.settings = preset.settings;
                            }
                        }
                    }).response.on_hover_text("Saved with the song. Choosing an instrument loads its default sound.");
                ui.horizontal(|ui| {
                    ui.label("Preset").on_hover_text("Sound edits apply to this session. Loading a song restores its instrument defaults.");
                    preset_picker(ui, &mut synth.settings);
                });
                oscillators(ui,&mut synth.settings,None,scopes,Some(synth.id));
                ui.horizontal(|ui| {
                    ui.label("Voice mode");
                    egui::ComboBox::from_id_salt("voice_mode").width(128.0).selected_text(synth.settings.mode.name()).show_ui(ui,|ui| {
                        for mode in [VoiceMode::Polyphonic,VoiceMode::Monophonic,VoiceMode::Legato] {ui.selectable_value(&mut synth.settings.mode,mode,mode.name());}
                    });
                });
                ui.horizontal(|ui| {
                    ui.label("Octave shift");
                    ui.add(egui::DragValue::new(&mut synth.settings.octave_shift).range(config::MIN_OCTAVE_SHIFT..=config::MAX_OCTAVE_SHIFT).speed(0.1));
                });
                // The display rounds to three places. Keep the preset's full precision until edited.
                ui.add(egui::Slider::new(&mut synth.settings.amplitude, 0.0..=config::MAX_SYNTH_AMPLITUDE)
                    .text("Amplitude").max_decimals(3).clamping(egui::SliderClamping::Edits));
                ui.separator();
                ui.horizontal(|ui| {
                    ui.colored_label(crate::theme::ENVELOPE,egui::RichText::new("Envelope").strong()).on_hover_text(envelope::HELP);
                    envelope::mode(ui, &mut synth.settings.env);
                });
                ui.spacing_mut().slider_width = 110.;
                envelope::sliders(ui, &mut synth.settings.env);
                ui.separator();
                body_resonance(ui, &mut synth.settings.body_resonance);
            });
        });
    select
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        envelope::Adsr,
        input::{InputId, InputKind},
        live_engine::SynthSettings,
    };
    #[test]
    fn pointer_drags_edit_resonance_and_attack() {
        use egui::{Event, PointerButton, vec2};
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut amount = 25;
        let mut env = Adsr::default();
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.set_width(360.);
                        ui.horizontal(|ui| knob::body(ui, &mut amount));
                        envelope::graph(ui, &mut env, None);
                    });
                },
            )
        };
        draw(vec![]);
        let frame = draw(vec![]);
        let center = |radius| {
            frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Circle(c) if c.radius == radius => Some(c.center),
                    _ => None,
                })
                .unwrap()
        };
        for (pos, delta) in [(center(14.), vec2(0., -18.)), (center(3.5), vec2(12., 0.))] {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Default::default(),
            };
            draw(vec![Event::PointerMoved(pos)]);
            draw(vec![button(pos, true)]);
            draw(vec![Event::PointerMoved(pos + delta)]);
            draw(vec![button(pos + delta, false)]);
        }
        assert!(amount > 25);
        assert!(env.attack_sec() > Adsr::default().attack_sec());
        env.validate().unwrap();
    }

    #[test]
    fn two_cards_show_all_settings_and_connected_inputs_without_changing_sound() {
        let settings = SynthSettings {
            amplitude: crate::config::LIVE_NOTE_AMPLITUDE,
            filter: Default::default(),
            body_resonance: 0,
            formants: None,
            phrase: None,
            oscillators: Waveform::Sine.into(),
            mode: VoiceMode::Polyphonic,
            env: Adsr::default(),
            octave_shift: 0,
        };
        let mut synths = [
            NamedSynth {
                id: 1,
                name: "Piano".into(),
                kind: InstrumentKind::Keys,
                drum_map: Vec::new(),
                settings,
            },
            NamedSynth {
                id: 2,
                name: "Pad".into(),
                kind: InstrumentKind::Pad,
                drum_map: Vec::new(),
                settings: SynthSettings {
                    oscillators: Waveform::Triangle.into(),
                    ..settings
                },
            },
        ];
        let inputs = [
            InputConfig {
                id: InputId(1),
                name: "Upper".into(),
                kind: InputKind::UpperKeys,
            },
            InputConfig {
                id: InputId(2),
                name: "Lower".into(),
                kind: InputKind::LowerKeys,
            },
        ];
        let routes = [
            NoteRoute {
                input: InputId(1),
                synth_id: 1,
            },
            NoteRoute {
                input: InputId(2),
                synth_id: 2,
            },
        ];
        let before = synths.iter().map(|s| s.settings).collect::<Vec<_>>();
        let ctx = egui::Context::default();
        let draw = |synths: &mut [NamedSynth; 2]| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(620.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.with_layout(
                            egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
                            |ui| {
                                for synth in synths.iter_mut() {
                                    ui.push_id(synth.id, |ui| {
                                        card(
                                            ui,
                                            synth,
                                            &inputs,
                                            &routes,
                                            false,
                                            &[0.0; 16],
                                            Some(&LayerScopes::default()),
                                        );
                                    });
                                }
                            },
                        );
                    });
                },
            )
        };
        draw(&mut synths);
        let output = draw(&mut synths);
        let text_positions = |label: &str| {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.job.text == label => Some(t.pos),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for label in [
            "Waveform",
            "Amplitude",
            "Voice mode",
            "Envelope",
            "Attack",
            "Decay",
            "Sustain",
            "Release",
        ] {
            assert_eq!(text_positions(label).len(), 2, "Both cards need {label}");
        }
        assert_eq!(text_positions("Inputs: Upper (Upper Keys)").len(), 1);
        assert_eq!(text_positions("Inputs: Lower (Lower Keys)").len(), 1);
        assert!((text_positions("Synth 1")[0].y - text_positions("Synth 2")[0].y).abs() < 2.0);
        assert_eq!(
            before,
            synths.iter().map(|s| s.settings).collect::<Vec<_>>()
        );
    }
}
