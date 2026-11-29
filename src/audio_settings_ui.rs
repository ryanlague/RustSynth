//! Buffer controls and read-only device diagnostics; no audio ownership here.
use crate::audio_settings::{AudioSettings, DeviceStatus, frames_ms};
use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsAction {
    None,
    Apply,
    Reconnect,
    ResetStats,
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    draft: &mut AudioSettings,
    applied: AudioSettings,
    engine_rate: u32,
    devices: &[DeviceStatus],
    bluetooth: &mut crate::bluetooth_monitor::BluetoothMonitor,
) -> SettingsAction {
    let mut action = SettingsAction::None;
    egui::CollapsingHeader::new("Bluetooth & audio settings").default_open(true).show(ui, |ui| {
        ui.label(format!("Engine sample rate: {engine_rate} Hz"));
        ui.weak("Settings apply to all output devices for this session. Larger buffers trade responsiveness for stability.");
        ui.horizontal_wrapped(|ui| {
            ui.label("Preset");
            for (label, preset) in AudioSettings::PRESETS {
                if ui.selectable_label(*draft == preset, label).clicked() { *draft = preset; }
            }
        });
        egui::Grid::new("audio_buffer_controls").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Device buffer");
            egui::ComboBox::from_id_salt("hardware_buffer").width(100.0).selected_text(format!("{} frames", draft.hardware_frames)).show_ui(ui, |ui| {
                for frames in [64,128,256,512,1024,2048,4096] { ui.selectable_value(&mut draft.hardware_frames, frames, format!("{frames} frames")); }
            });
            ui.small(format!("~{:.1} ms at engine rate; device limits apply", frames_ms(draft.hardware_frames as usize, engine_rate))); ui.end_row();
            ui.label("Queue capacity");
            egui::ComboBox::from_id_salt("queue_capacity").width(100.0).selected_text(format!("{} frames", draft.queue_frames)).show_ui(ui, |ui| {
                for frames in [1024,2048,4096,8192,16384] { ui.selectable_value(&mut draft.queue_frames, frames, format!("{frames} frames")); }
            });
            draft.reserve_frames = draft.reserve_frames.min(draft.queue_frames / 2);
            ui.small(format!("{} KiB per stereo device", draft.queue_frames * 2 * std::mem::size_of::<f32>() / 1024)); ui.end_row();
            ui.label("Jitter reserve");
            ui.add(egui::DragValue::new(&mut draft.reserve_frames).range(1..=draft.queue_frames / 2).suffix(" frames").speed(64));
            ui.small(format!("~{:.1} ms of extra scheduling headroom", draft.reserve_ms(engine_rate))); ui.end_row();
        });
        if let Err(error) = draft.validate() { ui.colored_label(ui.visuals().error_fg_color, error); }
        ui.checkbox(&mut draft.drift_correction, "Correct device clock drift")
            .on_hover_text("Keeps independently clocked devices near the target queue fill using small rate adjustments");
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(*draft != applied && draft.validate().is_ok(), egui::Button::new("Apply audio settings")).clicked() { action = SettingsAction::Apply; }
            if ui.button("Restore defaults").clicked() { *draft = AudioSettings::default(); }
            if ui.button("Reconnect outputs").clicked() { action = SettingsAction::Reconnect; }
            if ui.button("Reset counters").clicked() { action = SettingsAction::ResetStats; }
            if *draft != applied { ui.weak("Unapplied changes"); }
        });
        ui.small("Apply/reconnect briefly reopens streams; your notes, recordings, and loop position are preserved.");
        ui.separator();
        ui.strong("Device health & latency");
        ui.weak("Driver timing + queued audio are estimates, not measured speaker latency. Bluetooth can add further delay.");
        ui.small("For a laptop clock, select laptop speakers as Default output above; Bluetooth buses can keep their own device assignments.");
        egui::ScrollArea::horizontal().id_salt("audio_device_health").show(ui, |ui| {
            ui.vertical(|ui| {
                for (index, device) in devices.iter().enumerate() {
                    ui.push_id(index, |ui| { egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(240.0);
                        ui.add(egui::Label::new(egui::RichText::new(&device.name).strong()).truncate()).on_hover_text(&device.name);
                        ui.small(if device.clock { "ENGINE CLOCK" } else if device.buffering { "BUFFERING" } else { "BUFFERED OUTPUT" });
                        ui.label(format!("{} Hz · {} channels", device.rate, device.channels));
                        ui.small(format!("Requested device buffer: {}", device.requested_frames.map_or("driver default".into(), |n| format!("{n} frames"))));
                        ui.label(format!("Actual callback: {} frames", device.callback_frames));
                        ui.label(format!("Driver latency: {}", device.driver_latency_ms.map_or("not reported".into(), |ms| format!("{ms:.1} ms"))));
                        if !device.clock {
                            ui.add(egui::ProgressBar::new(device.queued_frames as f32 / device.queue_capacity.max(1) as f32)
                                .text(format!("{} / {} frames", device.queued_frames, device.queue_capacity)));
                            ui.label(format!("Queued audio: {:.1} ms", device.queue_ms));
                            if let Some(driver) = device.driver_latency_ms { ui.small(format!("Queue + driver: ~{:.1} ms", device.queue_ms + driver)); }
                            ui.small(format!("Clock correction: {:+.3}%", f64::from(device.drift_ppm) / 10000.0));
                        }
                        let errors = device.missing_frames + device.dropped_frames + device.skipped_callbacks;
                        let color = if errors > 0 { ui.visuals().error_fg_color } else { ui.visuals().text_color() };
                        ui.colored_label(color, format!("Missing: {} · Dropped: {}", device.missing_frames, device.dropped_frames));
                        ui.colored_label(color, format!("Skipped callbacks: {}", device.skipped_callbacks));
                    }); });
                }
            });
        });
        bluetooth.show(ui);
    });
    action
}

/// Edit persisted physical-device delays; the caller applies the resulting mixer config.
pub(crate) fn output_delays(
    ui: &mut egui::Ui,
    devices: &[crate::audio_output::OutputChoice],
    mixer: &mut crate::mixer::MixerConfig,
) -> bool {
    let mut delay_changed = false;
    ui.separator();
    ui.strong("Output delays");
    ui.weak("Added after bus delays; applies to every bus routed to that physical device.");
    for device in devices {
        ui.push_id((&device.id, "output_delay"), |ui| {
            ui.horizontal(|ui| {
                ui.label(&device.name);
                let previous = mixer
                    .output_delays
                    .iter()
                    .find(|d| d.device == device.id)
                    .map_or(0.0, |d| d.delay_ms);
                let mut ms = previous;
                if ui
                    .add(
                        eframe::egui::DragValue::new(&mut ms)
                            .range(0.0..=crate::config::MAX_AUDIO_DELAY_MS)
                            .speed(1.0)
                            .suffix(" ms"),
                    )
                    .changed()
                {
                    mixer.output_delays.retain(|d| d.device != device.id);
                    if ms > 0.0 {
                        mixer.output_delays.push(crate::mixer::OutputDelay {
                            device: device.id.clone(),
                            delay_ms: ms,
                        });
                    }
                    delay_changed = true;
                }
            });
        });
    }
    delay_changed
}

#[cfg(test)]
mod tests {
    use super::*;
    fn draw(
        ctx: &egui::Context,
        draft: &mut AudioSettings,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, SettingsAction) {
        let device = DeviceStatus {
            name: "Bluetooth speaker".into(),
            clock: false,
            rate: 44100,
            channels: 2,
            requested_frames: Some(1024),
            callback_frames: 1024,
            driver_latency_ms: Some(150.0),
            queued_frames: 2048,
            queue_capacity: 8192,
            queue_ms: 46.4,
            missing_frames: 2,
            dropped_frames: 0,
            skipped_callbacks: 0,
            drift_ppm: 120,
            buffering: false,
        };
        let mut action = SettingsAction::None;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 1000.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    action = show(
                        ui,
                        draft,
                        AudioSettings::default(),
                        44100,
                        std::slice::from_ref(&device),
                        &mut crate::bluetooth_monitor::BluetoothMonitor::default(),
                    );
                });
            },
        );
        (output, action)
    }
    fn position(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing {label}"))
    }
    fn click(ctx: &egui::Context, draft: &mut AudioSettings, pos: egui::Pos2) -> SettingsAction {
        let mut result = SettingsAction::None;
        for pressed in [true, false] {
            let (_, action) = draw(
                ctx,
                draft,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
            if action != SettingsAction::None {
                result = action;
            }
        }
        result
    }
    #[test]
    fn panel_shows_latency_and_health_and_requires_apply_for_preset_edits() {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.0);
        let mut draft = AudioSettings::default();
        let _ = draw(&ctx, &mut draft, vec![]);
        let (output, _) = draw(&ctx, &mut draft, vec![]);
        for label in [
            "Engine sample rate: 44100 Hz",
            "Driver latency: 150.0 ms",
            "Queued audio: 46.4 ms",
            "Missing: 2 · Dropped: 0",
            "macOS Bluetooth diagnostics",
            "Start Bluetooth monitor",
            "Queue-full drops: 0 · Other packet flushes: 0",
        ] {
            position(&output, label);
        }
        assert_eq!(
            click(&ctx, &mut draft, position(&output, "Extra safe")),
            SettingsAction::None
        );
        assert_eq!(draft, AudioSettings::PRESETS[3].1);
        let (output, _) = draw(&ctx, &mut draft, vec![]);
        assert_eq!(
            click(&ctx, &mut draft, position(&output, "Apply audio settings")),
            SettingsAction::Apply
        );
        let (output, _) = draw(&ctx, &mut draft, vec![]);
        click(&ctx, &mut draft, position(&output, "Restore defaults"));
        assert_eq!(draft, AudioSettings::default());
    }
}
