use crate::{
    config,
    live_engine::{LoopStatus, TrackStatus},
    mixer::{Bus, BusKind, Input, Mixer, MixerConfig, Send as BusSend, Source},
    synth_event::SynthEvent,
};
use eframe::egui;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

#[derive(Clone, Copy, PartialEq)]
struct TrackMix {
    volume: f32,
    muted: bool,
    solo: bool,
}

pub(crate) struct MixerUi {
    pub config: MixerConfig,
    pub error: Option<String>,
    pending: Option<Receiver<Box<Mixer>>>,
    channels: usize,
    selected_bus: u8,
    devices: Vec<crate::audio_output::OutputChoice>,
    default_device: Option<String>,
    sample_rate: u32,
    external_output: bool,
}
impl MixerUi {
    pub fn new(channels: usize) -> Self {
        Self {
            config: MixerConfig::for_device(channels),
            error: None,
            pending: None,
            channels,
            selected_bus: 1,
            devices: Vec::new(),
            default_device: None,
            sample_rate: config::LIVE_SAMPLE_RATE,
            external_output: false,
        }
    }
    pub fn set_devices(
        &mut self,
        devices: Vec<crate::audio_output::OutputChoice>,
        default: Option<&str>,
    ) {
        self.devices = devices;
        self.default_device = default.map(str::to_string);
        self.external_output = true;
    }
    pub fn poll(&mut self) {
        if let Some(reply) = &self.pending {
            match reply.try_recv() {
                Ok(old) => {
                    drop(old);
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.error = Some("Audio disconnected; mixer change was not confirmed".into());
                }
                Err(TryRecvError::Empty) => {}
            }
        }
    }
    pub fn add_source(&mut self, source: Source) {
        self.config.add_input(source);
    }
    pub fn reset_source(&mut self, source: Source) {
        self.config.inputs.retain(|i| i.source != source);
        self.config.add_input(source);
    }
    pub fn load(&mut self, config: MixerConfig, channels: usize) {
        if !config.buses.iter().any(|bus| bus.id == self.selected_bus) {
            self.selected_bus = config.buses[0].id;
        }
        self.config = config;
        self.channels = channels;
        self.error = None;
    }
    pub fn apply(&mut self, sender: &Sender<SynthEvent>) {
        if self.external_output {
            self.error = self.config.validate(config::MAX_OUTPUT_CHANNELS).err();
            return;
        }
        self.error = Mixer::prepare_at_rate(self.config.clone(), self.channels, self.sample_rate)
            .and_then(|mixer| self.send_mixer(mixer, sender))
            .err();
    }

    pub(crate) fn send_mixer(
        &mut self,
        mixer: Box<Mixer>,
        sender: &Sender<SynthEvent>,
    ) -> Result<(), String> {
        let (reply, receiver) = std::sync::mpsc::sync_channel(1);
        sender
            .send(SynthEvent::SetMixer(mixer, reply))
            .map_err(|_| "Audio disconnected")?;
        self.pending = Some(receiver);
        Ok(())
    }
    fn add_bus(&mut self) {
        if let Some(id) = (1..=config::MAX_MIXER_BUSES as u8)
            .find(|id| !self.config.buses.iter().any(|bus| bus.id == *id))
        {
            self.config.buses.push(Bus {
                id,
                name: format!("Bus {id}"),
                device: None,
                delay_ms: 0.0,
                kind: BusKind::Stereo,
                outputs: [None, None],
                gain: 1.0,
                muted: false,
                solo: false,
            });
            self.error = None;
        } else {
            self.error = Some(format!(
                "Bus limit reached: maximum {} buses",
                config::MAX_MIXER_BUSES
            ));
        }
    }
    fn delete_bus(&mut self, id: u8) {
        if self.config.buses.len() == 1 {
            self.error = Some("Cannot delete the last bus".into());
            return;
        }
        self.config.buses.retain(|bus| bus.id != id);
        for input in &mut self.config.inputs {
            input.sends.retain(|send| send.bus != id);
        }
        if self.selected_bus == id {
            self.selected_bus = self.config.buses[0].id;
        }
    }
    #[cfg(test)]
    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        status: &LoopStatus,
        sources: &[(Source, String)],
        tracks: &[TrackStatus],
        sender: &Sender<SynthEvent>,
    ) {
        self.draw_with_track_controls(ui, status, sources, tracks, sender, |ui, id| {
            ui.strong(format!("Track {id}"));
        });
    }

    pub fn draw_with_track_controls(
        &mut self,
        ui: &mut egui::Ui,
        status: &LoopStatus,
        sources: &[(Source, String)],
        tracks: &[TrackStatus],
        sender: &Sender<SynthEvent>,
        mut recording_controls: impl FnMut(&mut egui::Ui, u8),
    ) {
        if self.channels != status.output_channels
            && self.config == MixerConfig::for_device(self.channels)
        {
            self.config = MixerConfig::for_device(status.output_channels);
        }
        self.channels = status.output_channels;
        self.sample_rate = status.sample_rate;
        for (source, _) in sources {
            self.add_source(*source);
        }
        let before = self.config.clone();
        if !self
            .config
            .buses
            .iter()
            .any(|bus| bus.id == self.selected_bus)
        {
            self.selected_bus = self.config.buses[0].id;
        }
        egui::CollapsingHeader::new("Audio Mixer")
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("MIXING CONSOLE");
                    ui.weak(format!(
                        "{} outputs · {} / {} buses",
                        self.channels,
                        self.config.buses.len(),
                        config::MAX_MIXER_BUSES
                    ));
                    if ui.button("Reset peaks").clicked() {
                        let _ = sender.send(SynthEvent::ResetMixerMeters);
                    }
                });
                if status.output_clipped {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        "CLIP · Reduce send or bus levels, then reset peaks.",
                    );
                }
                ui.add_enabled_ui(self.pending.is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Mix bus");
                        let name = &self
                            .config
                            .buses
                            .iter()
                            .find(|b| b.id == self.selected_bus)
                            .unwrap()
                            .name;
                        egui::ComboBox::from_id_salt("fader_bus")
                            .selected_text(name)
                            .width(130.0)
                            .show_ui(ui, |ui| {
                                for bus in &self.config.buses {
                                    ui.selectable_value(&mut self.selected_bus, bus.id, &bus.name);
                                }
                            });
                        if ui.button("Add bus").clicked() {
                            self.add_bus();
                        }
                    });
                    ui.weak(
                    "Track faders control volume. SEND adjusts the selected bus; other bus mixes stay active.",
                );
                    let selected = self
                        .config
                        .buses
                        .iter()
                        .find(|bus| bus.id == self.selected_bus)
                        .unwrap()
                        .clone();
                    let routing_buses = self.config.buses.clone();
                    let routing = StripRouting { selected: &selected, buses: &routing_buses };
                    let outputs = BusOutputs { channels: self.channels, devices: self.devices.clone(), default: self.default_device.clone() };
                    let mut delete = None;
                    let mut track_edits = Vec::new();
                    egui::ScrollArea::horizontal()
                        .id_salt("mixer_strips")
                        .scroll_source(egui::scroll_area::ScrollSource { drag: false, ..Default::default() })
                        .show(ui, |ui| {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                for (source, name) in sources {
                                    let input = self
                                        .config
                                        .inputs
                                        .iter_mut()
                                        .find(|i| i.source == *source)
                                        .unwrap();
                                    let mut controls = match source {
                                        Source::Track(id) => tracks
                                            .iter()
                                            .find(|track| track.id == *id)
                                            .map(|track| TrackMix {
                                                volume: track.volume,
                                                muted: track.muted,
                                                solo: track.solo,
                                            }),
                                        Source::Click => Some(TrackMix { volume: 1.0, muted: !status.click_enabled, solo: status.click_solo }),
                                        _ => None,
                                    };
                                    let before = controls;
                                    ui.push_id(("input", source), |ui| {
                                        input_strip(
                                            ui,
                                            input,
                                            name,
                                            &routing,
                                            match source {
                                                Source::Track(id) => Some(
                                                    tracks
                                                        .iter()
                                                        .find(|track| track.id == *id)
                                                        .map_or(
                                                            status.track_levels[usize::from(*id)],
                                                            |track| track.level,
                                                        ),
                                                ),
                                                Source::Synth(id) => Some(status.synth_levels[usize::from(*id)]),
                                                Source::Click => None,
                                            },
                                            controls.as_mut(),
                                            &mut recording_controls,
                                        );
                                    });
                                    if let (Some(before), Some(after)) = (before, controls) && before != after {
                                        track_edits.push((*source, before, after));
                                    }
                                }
                                ui.separator();
                                for (index, bus) in self.config.buses.iter_mut().enumerate() {
                                    ui.push_id(("bus", bus.id), |ui| {
                                        if bus_strip(
                                            ui,
                                            bus,
                                            status.bus_levels[index],
                                            status.bus_peaks[index],
                                            &outputs,
                                        ) {
                                            delete = Some(bus.id);
                                        }
                                    });
                                }
                            });
                        });
                    if let Some(id) = delete {
                        self.delete_bus(id);
                    }
                    for (source, before, after) in track_edits {
                        if source == Source::Click {
                            if before.muted != after.muted { let _ = sender.send(SynthEvent::SetClick(!after.muted)); }
                            if before.solo != after.solo { let _ = sender.send(SynthEvent::SoloClick(after.solo)); }
                            continue;
                        }
                        let Source::Track(id) = source else { continue; };
                        if before.volume != after.volume {
                            let _ = sender.send(SynthEvent::TrackVolume {
                                id,
                                volume: after.volume,
                            });
                        }
                        if before.muted != after.muted {
                            let _ = sender.send(SynthEvent::MuteTrack {
                                id,
                                muted: after.muted,
                            });
                        }
                        if before.solo != after.solo {
                            let _ = sender.send(SynthEvent::SoloTrack {
                                id,
                                solo: after.solo,
                            });
                        }
                    }
                });
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            });
        if before != self.config {
            self.apply(sender);
        }
    }
}
const STRIP_WIDTH: f32 = 152.0;
const CHANNEL_BUTTON_TOP_GAP: f32 = 6.0;
const FADER_HEIGHT: f32 = 190.0;
const STRIP_HEADER_HEIGHT: f32 = 230.0;
const BUS_COLOR: egui::Color32 = egui::Color32::from_rgb(223, 184, 93);

fn strip_frame(ui: &mut egui::Ui, color: egui::Color32, contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(egui::Color32::from_rgb(47, 48, 51))
        .stroke(egui::Stroke::new(
            1.0_f32,
            egui::Color32::from_rgb(61, 65, 72),
        ))
        .corner_radius(2)
        .inner_margin(6)
        .show(ui, |ui| {
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(STRIP_WIDTH);
                ui.set_max_width(STRIP_WIDTH);
                ui.visuals_mut().selection.bg_fill = color.gamma_multiply(0.55);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(STRIP_WIDTH, 3.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 1, color);
                ui.add_space(6.0);
                contents(ui);
            });
        });
}
struct StripRouting<'a> {
    selected: &'a Bus,
    buses: &'a [Bus],
}

fn route_selectors(ui: &mut egui::Ui, input: &mut Input, buses: &[Bus]) {
    ui.small("ROUTE TO");
    egui::ScrollArea::vertical().id_salt("channel_routes").max_height(50.0).show(ui, |ui| {
        let routes: Vec<_> = input.sends.iter().map(|send| Some(send.bus))
            .chain((input.sends.len() < buses.len()).then_some(None)).collect();
        for (index, old) in routes.into_iter().enumerate() {
            let mut destination = old;
            egui::ComboBox::from_id_salt(("route", index))
                .width(STRIP_WIDTH - 12.0)
                .selected_text(old.and_then(|id| buses.iter().find(|bus| bus.id == id)).map_or("None", |bus| bus.name.as_str()))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut destination, None, "None");
                    for bus in buses {
                        if Some(bus.id) == old || !input.sends.iter().any(|send| send.bus == bus.id) {
                            ui.selectable_value(&mut destination, Some(bus.id), &bus.name);
                        }
                    }
                }).response.on_hover_text("Choose a destination bus, or None to disconnect. Use the empty row for another bus.");
            if destination != old {
                if let Some(id) = old {
                    if let Some(next) = destination {
                        if let Some(send) = input.sends.iter_mut().find(|send| send.bus == id) { send.bus = next; }
                    } else { input.sends.retain(|send| send.bus != id); }
                } else if let Some(bus) = destination {
                    input.sends.push(BusSend { bus, gain: 1.0, pan: 0.0 });
                }
            }
        }
    });
}

fn input_strip(
    ui: &mut egui::Ui,
    input: &mut Input,
    name: &str,
    routing: &StripRouting<'_>,
    level: Option<f32>,
    mut controls: Option<&mut TrackMix>,
    recording_controls: &mut impl FnMut(&mut egui::Ui, u8),
) {
    let bus = routing.selected;
    let (kind, color) = match input.source {
        Source::Track(_) => ("TRACK", egui::Color32::from_rgb(88, 177, 211)),
        Source::Synth(_) => ("LIVE SYNTH", egui::Color32::from_rgb(178, 143, 221)),
        Source::Click => ("CLICK", egui::Color32::from_rgb(124, 193, 148)),
    };
    strip_frame(ui, color, |ui| {
        let mut enabled = input.sends.iter().any(|s| s.bus == bus.id);
        let mut gain = input
            .sends
            .iter()
            .find(|s| s.bus == bus.id)
            .map_or(1.0, |s| s.gain);
        let mut pan = input
            .sends
            .iter()
            .find(|s| s.bus == bus.id)
            .map_or(0.0, |s| s.pan);
        ui.allocate_ui_with_layout(
            egui::vec2(STRIP_WIDTH, STRIP_HEADER_HEIGHT),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                ui.set_min_height(STRIP_HEADER_HEIGHT);
                ui.colored_label(color, egui::RichText::new(kind).small().strong());
                if let Source::Track(id) = input.source {
                    recording_controls(ui, id);
                } else {
                    ui.add(egui::Label::new(egui::RichText::new(name).strong()).truncate())
                        .on_hover_text(name);
                }
                route_selectors(ui, input, routing.buses);
                enabled = input.sends.iter().any(|send| send.bus == bus.id);
                if let Some(send) = input.sends.iter().find(|send| send.bus == bus.id) {
                    gain = send.gain;
                    pan = send.pan;
                }
                if matches!(input.source, Source::Track(_)) {
                    ui.horizontal(|ui| {
                        ui.small("SEND");
                        ui.spacing_mut().slider_width = 70.0;
                        ui.add_enabled(
                            enabled,
                            egui::Slider::new(&mut gain, 0.0..=config::MAX_MIXER_GAIN)
                                .show_value(false),
                        )
                        .on_hover_text(
                            "Send gain to the selected bus; other bus mixes stay active",
                        );
                    });
                }
            },
        );
        ui.add_enabled_ui(enabled && bus.kind == BusKind::Stereo, |ui| {
            ui.vertical_centered(|ui| {
                pan_knob(ui, &mut pan);
            });
        });
        let track_volume = matches!(input.source, Source::Track(_));
        ui.add_enabled_ui(track_volume || enabled, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(13.0);
                if track_volume {
                    if let Some(controls) = controls.as_deref_mut() {
                        fader(ui, &mut controls.volume, "Track volume", 1.0);
                    }
                } else {
                    fader(ui, &mut gain, "Send level", config::MAX_MIXER_GAIN);
                }
                if let Some(level) = level {
                    level_meter(ui, level);
                } else {
                    ui.allocate_exact_size(egui::vec2(12.0, FADER_HEIGHT), egui::Sense::hover());
                }
            });
        });
        ui.add_space(CHANNEL_BUTTON_TOP_GAP);
        ui.vertical_centered(|ui| {
            ui.horizontal(|ui| {
                ui.add_space(32.0);
                if let Some(controls) = controls.as_deref_mut() {
                    channel_button(
                        ui,
                        &mut controls.muted,
                        "M",
                        "Mute channel",
                        egui::Color32::from_rgb(91, 145, 218),
                    );
                    channel_button(ui, &mut controls.solo, "S", "Solo channel", BUS_COLOR);
                } else {
                    ui.allocate_space(egui::vec2(60.0, 22.0));
                }
            });
            let value = if track_volume {
                controls.as_ref().map_or(1.0, |c| c.volume)
            } else if enabled {
                gain
            } else {
                0.0
            };
            ui.monospace(gain_label(value));
            ui.small(if track_volume {
                "VOLUME"
            } else if enabled {
                "SEND LEVEL"
            } else {
                "DISCONNECTED"
            });
            name_plate(ui, name, color);
        });
        if let Some(send) = input.sends.iter_mut().find(|s| s.bus == bus.id) {
            send.gain = gain;
            send.pan = pan;
        }
    });
}
struct BusOutputs {
    channels: usize,
    devices: Vec<crate::audio_output::OutputChoice>,
    default: Option<String>,
}
fn bus_strip(
    ui: &mut egui::Ui,
    bus: &mut Bus,
    level: f32,
    peak: f32,
    outputs: &BusOutputs,
) -> bool {
    let mut channels = outputs.channels;
    let mut delete = false;
    strip_frame(ui, BUS_COLOR, |ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(STRIP_WIDTH, STRIP_HEADER_HEIGHT),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                ui.set_min_height(STRIP_HEADER_HEIGHT);
                ui.colored_label(
                    BUS_COLOR,
                    egui::RichText::new(format!("BUS {}", bus.id))
                        .small()
                        .strong(),
                );
                ui.add(egui::TextEdit::singleline(&mut bus.name).desired_width(STRIP_WIDTH));
                if !outputs.devices.is_empty() {
                    ui.small("DEVICE");
                    egui::ComboBox::from_id_salt("bus_device")
                        .width(STRIP_WIDTH - 12.0)
                        .selected_text(bus.device.as_ref().map_or("Default", |id| {
                            outputs
                                .devices
                                .iter()
                                .find(|device| &device.id == id)
                                .map_or("Unavailable", |device| device.name.as_str())
                        }))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut bus.device, None, "Default");
                            for device in &outputs.devices {
                                ui.selectable_value(
                                    &mut bus.device,
                                    Some(device.id.clone()),
                                    &device.name,
                                );
                            }
                        });
                    channels = bus
                        .device
                        .as_deref()
                        .or(outputs.default.as_deref())
                        .and_then(|id| outputs.devices.iter().find(|device| device.id == id))
                        .map_or(0, |device| device.channels);
                }
                let old = bus.kind;
                egui::ComboBox::from_id_salt("kind")
                    .width(STRIP_WIDTH - 12.0)
                    .selected_text(format!("{:?}", bus.kind))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut bus.kind, BusKind::Mono, "Mono");
                        ui.selectable_value(&mut bus.kind, BusKind::Stereo, "Stereo");
                    });
                if old != bus.kind {
                    bus.outputs[1] = if bus.kind == BusKind::Stereo && channels > 1 {
                        (1..=channels as u8).find(|n| Some(*n) != bus.outputs[0])
                    } else {
                        None
                    };
                }
                ui.horizontal(|ui| {
                    ui.small(if bus.kind == BusKind::Stereo {
                        "L"
                    } else {
                        "OUT"
                    });
                    output_selector(ui, "left", &mut bus.outputs[0], channels);
                });
                if bus.kind == BusKind::Stereo {
                    ui.horizontal(|ui| {
                        ui.small("R");
                        output_selector(ui, "right", &mut bus.outputs[1], channels);
                    });
                } else {
                    ui.add_space(21.0);
                }
            },
        );
        ui.horizontal(|ui| {
            ui.small("DLY")
                .on_hover_text("Additional bus delay; added to the destination device delay");
            ui.add(
                egui::DragValue::new(&mut bus.delay_ms)
                    .range(0.0..=config::MAX_AUDIO_DELAY_MS)
                    .speed(1.0)
                    .suffix(" ms"),
            );
        });
        ui.allocate_space(egui::vec2(STRIP_WIDTH, 37.0));
        ui.horizontal(|ui| {
            ui.add_space(13.0);
            fader(ui, &mut bus.gain, "Bus level", config::MAX_MIXER_GAIN);
            level_meter(ui, level);
        });
        ui.add_space(CHANNEL_BUTTON_TOP_GAP);
        ui.vertical_centered(|ui| {
            ui.horizontal(|ui| {
                ui.add_space(32.0);
                channel_button(
                    ui,
                    &mut bus.muted,
                    "M",
                    "Mute bus",
                    egui::Color32::from_rgb(91, 145, 218),
                );
                channel_button(ui, &mut bus.solo, "S", "Solo bus", BUS_COLOR);
            });
            ui.monospace(gain_label(bus.gain));
            ui.small(format!("PEAK {}", gain_label(peak)));
            name_plate(ui, &bus.name, BUS_COLOR);
            if ui.small_button("×").on_hover_text("Delete bus").clicked() {
                delete = true;
            }
        });
    });
    delete
}
fn name_plate(ui: &mut egui::Ui, name: &str, color: egui::Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.45))
        .inner_margin(4)
        .show(ui, |ui| {
            ui.set_width(STRIP_WIDTH - 8.0);
            ui.add(egui::Label::new(egui::RichText::new(name).strong()).truncate())
                .on_hover_text(name);
        });
}

fn channel_button(
    ui: &mut egui::Ui,
    value: &mut bool,
    label: &str,
    help: &str,
    color: egui::Color32,
) {
    let fill = if *value {
        color
    } else {
        egui::Color32::from_gray(60)
    };
    let text = if *value {
        egui::Color32::BLACK
    } else {
        egui::Color32::LIGHT_GRAY
    };
    if ui
        .add(
            egui::Button::new(egui::RichText::new(label).strong().color(text))
                .fill(fill)
                .min_size(egui::vec2(26.0, 22.0)),
        )
        .on_hover_text(help)
        .clicked()
    {
        *value = !*value;
    }
}

fn pan_knob(ui: &mut egui::Ui, pan: &mut f32) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(42.0, 58.0), egui::Sense::click_and_drag());
    if response.dragged() {
        *pan = (*pan - response.drag_delta().y * 0.012).clamp(-1.0, 1.0);
    }
    if response.clicked() {
        response.request_focus();
    }
    if response.has_focus() {
        ui.input(|input| {
            if input.key_pressed(egui::Key::ArrowLeft) {
                *pan = (*pan - 0.05).max(-1.0);
            }
            if input.key_pressed(egui::Key::ArrowRight) {
                *pan = (*pan + 0.05).min(1.0);
            }
        });
    }
    if response.double_clicked() {
        *pan = 0.0;
    }
    let center = rect.center_top() + egui::vec2(0.0, 22.0);
    let painter = ui.painter();
    painter.circle_filled(
        center + egui::vec2(0.0, 2.0),
        17.0,
        egui::Color32::from_gray(22),
    );
    painter.circle_filled(center, 15.0, egui::Color32::from_gray(79));
    painter.circle_stroke(
        center,
        15.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_gray(120)),
    );
    let angle = -std::f32::consts::FRAC_PI_2 + *pan * std::f32::consts::PI * 0.75;
    let direction = egui::vec2(angle.cos(), angle.sin());
    painter.line_segment(
        [center + direction * 5.0, center + direction * 13.0],
        egui::Stroke::new(2.0_f32, egui::Color32::LIGHT_GRAY),
    );
    let label = if pan.abs() < 0.01 {
        "C".into()
    } else {
        format!(
            "{} {:.0}",
            if *pan < 0.0 { "L" } else { "R" },
            pan.abs() * 100.0
        )
    };
    painter.text(
        rect.center_bottom(),
        egui::Align2::CENTER_BOTTOM,
        label,
        egui::FontId::monospace(10.0),
        egui::Color32::LIGHT_GRAY,
    );
    response.on_hover_text("Pan for the selected bus · drag vertically or use left/right arrows · double-click to center");
}

fn fader(ui: &mut egui::Ui, gain: &mut f32, description: &str, maximum: f32) {
    ui.spacing_mut().slider_width = FADER_HEIGHT;
    let response = ui
        .add(
            egui::Slider::new(gain, 0.0..=maximum)
                .vertical()
                .show_value(false)
                .handle_shape(egui::style::HandleShape::Rect { aspect_ratio: 0.35 }),
        )
        .on_hover_text(format!("{description} · double-click for unity (0 dB)"));
    if response.double_clicked() {
        *gain = 1.0;
    }
    let (scale, _) = ui.allocate_exact_size(egui::vec2(27.0, FADER_HEIGHT), egui::Sense::hover());
    for (level, label) in [
        (config::MAX_MIXER_GAIN, "+6"),
        (1.0, "0"),
        (0.5, "−6"),
        (0.0, "−∞"),
    ] {
        if level > maximum {
            continue;
        }
        let y = egui::lerp(scale.bottom()..=scale.top(), level / maximum);
        ui.painter().text(
            egui::pos2(scale.left(), y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::monospace(10.0),
            ui.visuals().weak_text_color(),
        );
    }
}
fn level_meter(ui: &mut egui::Ui, peak: f32) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(12.0, FADER_HEIGHT), egui::Sense::hover());
    response.on_hover_text(
        "Channel level before bus sends, after track volume, mute, and solo; bus meters show bus output",
    );
    let db = if peak > 0.0 {
        20.0 * peak.log10()
    } else {
        -60.0
    };
    let filled = ((db + 48.0) / 54.0).clamp(0.0, 1.0);
    for segment in 0..24 {
        let fraction = segment as f32 / 24.0;
        let bottom = rect.bottom() - fraction * rect.height();
        let cell = egui::Rect::from_min_max(
            egui::pos2(rect.left(), bottom - rect.height() / 24.0 + 1.0),
            egui::pos2(rect.right(), bottom),
        );
        let color = if fraction > 0.88 {
            egui::Color32::from_rgb(227, 82, 78)
        } else if fraction > 0.72 {
            BUS_COLOR
        } else {
            egui::Color32::from_rgb(96, 198, 133)
        };
        ui.painter().rect_filled(
            cell,
            1,
            if fraction < filled {
                color
            } else {
                color.gamma_multiply(0.12)
            },
        );
    }
}
fn gain_label(gain: f32) -> String {
    if gain <= 0.0 {
        "−∞ dB".into()
    } else {
        format!("{:+.1} dB", 20.0 * gain.log10())
    }
}

fn output_selector(ui: &mut egui::Ui, id: &str, output: &mut Option<u8>, channels: usize) {
    egui::ComboBox::from_id_salt(id)
        .width(50.0)
        .selected_text(output.map_or("None".into(), |n| n.to_string()))
        .show_ui(ui, |ui| {
            ui.selectable_value(output, None, "None");
            for channel in 1..=channels as u8 {
                ui.selectable_value(output, Some(channel), channel.to_string());
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, PointerButton, Pos2};
    fn draw(
        panel: &mut MixerUi,
        ctx: &egui::Context,
        status: &LoopStatus,
        sender: &Sender<SynthEvent>,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(800.0, 1200.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    panel.draw(
                        ui,
                        status,
                        &[(Source::Track(1), "Track 1".into())],
                        &[TrackStatus {
                            is_audio: false,
                            id: 1,
                            synth_id: 1,
                            input: None,
                            state: crate::looper::LoopState::Stopped,
                            armed: false,
                            muted: false,
                            solo: false,
                            volume: 1.0,
                            recording_full: false,
                            level: 0.0,
                        }],
                        sender,
                    )
                });
            },
        )
    }
    fn text(output: &egui::FullOutput, label: &str) -> Pos2 {
        output
            .shapes
            .iter()
            .rev()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == label => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing {label}"))
    }
    fn channel_text(output: &egui::FullOutput, label: &str) -> Pos2 {
        output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if text.galley.job.text == label && text.pos.x < STRIP_WIDTH + 30.0 =>
                {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing channel label {label}"))
    }
    fn click(
        panel: &mut MixerUi,
        ctx: &egui::Context,
        status: &LoopStatus,
        sender: &Sender<SynthEvent>,
        pos: Pos2,
    ) {
        for pressed in [true, false] {
            draw(
                panel,
                ctx,
                status,
                sender,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }
    fn acknowledge(receiver: &Receiver<SynthEvent>, panel: &mut MixerUi) {
        while let Ok(event) = receiver.try_recv() {
            if let SynthEvent::SetMixer(mixer, reply) = event {
                reply
                    .try_send(mixer)
                    .unwrap_or_else(|_| panic!("reply failed"));
            }
        }
        panel.poll();
    }
    #[test]
    fn bus_solo_button_toggles_and_sends_updated_mixer() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut panel = MixerUi::new(2);
        let ctx = egui::Context::default();
        let status = LoopStatus::default();
        draw(&mut panel, &ctx, &status, &sender, vec![]);
        for expected in [true, false] {
            let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
            let buttons: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == "S" => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(buttons.len(), 2);
            click(&mut panel, &ctx, &status, &sender, buttons[1]);
            assert_eq!(panel.config.buses[0].solo, expected);
            let SynthEvent::SetMixer(mixer, reply) = receiver.try_recv().unwrap() else {
                panic!("expected mixer update")
            };
            assert_eq!(mixer.config.buses[0].solo, expected);
            assert!(reply.try_send(mixer).is_ok());
            panel.poll();
        }
    }

    #[test]
    fn channel_meter_is_independent_of_the_selected_bus_send() {
        let mut buses = MixerConfig::default().buses;
        let mut second = buses[0].clone();
        second.id = 2;
        buses.push(second);
        let mut input = Input {
            source: Source::Track(2),
            sends: vec![BusSend {
                bus: 2,
                gain: 0.1,
                pan: 0.0,
            }],
        };
        let ctx = egui::Context::default();
        let mut counts = Vec::new();
        for (selected, level) in [(0, 0.25), (1, 0.25), (1, 0.0)] {
            let mut controls = TrackMix {
                volume: 1.0,
                muted: false,
                solo: false,
            };
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(400.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        input_strip(
                            ui,
                            &mut input,
                            "Track 2",
                            &StripRouting {
                                selected: &buses[selected],
                                buses: &buses,
                            },
                            Some(level),
                            Some(&mut controls),
                            &mut |_, _| {},
                        );
                    });
                },
            );
            counts.push(
                output
                    .shapes
                    .iter()
                    .filter(|shape| {
                        matches!(&shape.shape,
                egui::Shape::Rect(rect) if rect.fill == egui::Color32::from_rgb(96, 198, 133))
                    })
                    .count(),
            );
        }
        assert!(
            counts[0] > 0,
            "A channel routed to another bus must still show signal"
        );
        assert_eq!(
            counts[0], counts[1],
            "Selecting a different send must not change channel metering"
        );
        assert_eq!(counts[2], 0, "Silence must produce an empty channel meter");
    }

    #[test]
    fn bus_device_selector_changes_only_the_destination_device() {
        use crate::audio_output::OutputChoice;
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut panel = MixerUi::new(4);
        panel.set_devices(
            vec![
                OutputChoice {
                    id: "laptop".into(),
                    name: "Laptop".into(),
                    channels: 2,
                },
                OutputChoice {
                    id: "speaker".into(),
                    name: "External speaker".into(),
                    channels: 2,
                },
            ],
            Some("laptop"),
        );
        let status = LoopStatus {
            output_channels: 4,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        draw(&mut panel, &ctx, &status, &sender, vec![]);
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(&mut panel, &ctx, &status, &sender, text(&output, "Default"));
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(
            &mut panel,
            &ctx,
            &status,
            &sender,
            text(&output, "External speaker"),
        );
        assert_eq!(panel.config.buses[0].device.as_deref(), Some("speaker"));
        assert_eq!(panel.config.buses[0].outputs, [Some(1), Some(2)]);
        assert_eq!(panel.config.buses[0].gain, 1.0);
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(
            &mut panel,
            &ctx,
            &status,
            &sender,
            text(&output, "External speaker"),
        );
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(&mut panel, &ctx, &status, &sender, text(&output, "Default"));
        assert_eq!(panel.config.buses[0].device, None);
    }

    #[test]
    fn click_strip_mute_and_solo_send_audio_commands() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut panel = MixerUi::new(2);
        let ctx = egui::Context::default();
        let status = LoopStatus::default();
        let mut frame = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(800.0, 1200.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        panel.draw(
                            ui,
                            &status,
                            &[(Source::Click, "Click".into())],
                            &[],
                            &sender,
                        );
                    });
                },
            )
        };
        frame(vec![]);
        for label in ["M", "S"] {
            let output = frame(vec![]);
            // The click strip precedes the bus strip.
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.job.text == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap();
            for pressed in [true, false] {
                frame(vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
            let event = receiver.try_recv().unwrap();
            assert!(match label {
                "M" => matches!(event, SynthEvent::SetClick(false)),
                _ => matches!(event, SynthEvent::SoloClick(true)),
            });
        }
    }

    #[test]
    fn track_mute_and_solo_are_controlled_from_the_mixer() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut panel = MixerUi::new(2);
        let ctx = egui::Context::default();
        let status = LoopStatus::default();
        draw(&mut panel, &ctx, &status, &sender, vec![]);
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(
            &mut panel,
            &ctx,
            &status,
            &sender,
            channel_text(&output, "S"),
        );
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::SoloTrack { id: 1, solo: true }
        ));
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        // Track MUTE is the first of the track and master buttons.
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == "M" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        click(&mut panel, &ctx, &status, &sender, pos);
        assert!(matches!(
            receiver.try_recv().unwrap(),
            SynthEvent::MuteTrack { id: 1, muted: true }
        ));
    }

    #[test]
    fn console_faders_align_and_dragging_a_track_changes_its_volume() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut panel = MixerUi::new(2);
        let status = LoopStatus::default();
        let ctx = egui::Context::default();
        draw(&mut panel, &ctx, &status, &sender, vec![]);
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        let zero_ticks: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == "−∞" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .collect();
        assert_eq!(zero_ticks.len(), 2);
        assert!(
            (zero_ticks[0].y - zero_ticks[1].y).abs() < 2.0,
            "Faders should line up across strips: {zero_ticks:?}"
        );
        let start = zero_ticks[0] - egui::vec2(22.0, FADER_HEIGHT);
        let end = start + egui::vec2(0.0, 40.0);
        draw(
            &mut panel,
            &ctx,
            &status,
            &sender,
            vec![
                Event::PointerMoved(start),
                Event::PointerButton {
                    pos: start,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
        );
        draw(
            &mut panel,
            &ctx,
            &status,
            &sender,
            vec![Event::PointerMoved(end)],
        );
        draw(
            &mut panel,
            &ctx,
            &status,
            &sender,
            vec![Event::PointerButton {
                pos: end,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        );
        assert!(receiver.try_iter().any(
            |event| matches!(event, SynthEvent::TrackVolume { id: 1, volume } if volume < 0.95)
        ));
        assert_eq!(panel.config.inputs[0].sends[0].gain, 1.0);
    }

    #[test]
    fn ui_adds_buses_maps_outputs_and_enables_multiple_sends() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut panel = MixerUi::new(6);
        let status = LoopStatus {
            output_channels: 6,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        draw(&mut panel, &ctx, &status, &sender, vec![]);
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(&mut panel, &ctx, &status, &sender, text(&output, "1"));
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(&mut panel, &ctx, &status, &sender, text(&output, "4"));
        acknowledge(&receiver, &mut panel);
        assert_eq!(panel.config.buses[0].outputs[0], Some(4));
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(&mut panel, &ctx, &status, &sender, text(&output, "2"));
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(&mut panel, &ctx, &status, &sender, text(&output, "5"));
        acknowledge(&receiver, &mut panel);
        assert_eq!(panel.config.buses[0].outputs, [Some(4), Some(5)]);
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(&mut panel, &ctx, &status, &sender, text(&output, "Add bus"));
        acknowledge(&receiver, &mut panel);
        assert_eq!(panel.config.buses.len(), 2);
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        let mix_selector = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == config::MAIN_OUTPUT_DEFAULT_LABEL => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        click(&mut panel, &ctx, &status, &sender, mix_selector);
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(&mut panel, &ctx, &status, &sender, text(&output, "Bus 2"));
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(
            &mut panel,
            &ctx,
            &status,
            &sender,
            channel_text(&output, "None"),
        );
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(
            &mut panel,
            &ctx,
            &status,
            &sender,
            channel_text(&output, "Bus 2"),
        );
        acknowledge(&receiver, &mut panel);
        assert_eq!(panel.config.inputs[0].sends.len(), 2);
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(
            &mut panel,
            &ctx,
            &status,
            &sender,
            channel_text(&output, "Bus 2"),
        );
        let output = draw(&mut panel, &ctx, &status, &sender, vec![]);
        click(
            &mut panel,
            &ctx,
            &status,
            &sender,
            channel_text(&output, "None"),
        );
        acknowledge(&receiver, &mut panel);
        assert_eq!(panel.config.inputs[0].sends.len(), 1);
        assert_eq!(panel.config.inputs[0].sends[0].bus, 1);
        assert!(panel.error.is_none());
    }
}
