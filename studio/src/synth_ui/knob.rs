//! A normalized rotary control paired with a precise numeric editor.
use crate::{synth::ToneFilter, theme};
use eframe::egui::{self, Color32, Vec2, vec2};

fn dial(ui: &mut egui::Ui, position: &mut f64, color: Color32, label: &str) -> egui::Response {
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(36., 36.), egui::Sense::click_and_drag());
    if response.clicked() {
        response.request_focus();
    }
    let mut delta = 0.;
    if response.drag_started() {
        ui.data_mut(|d| d.insert_temp(response.id, *position));
    }
    if response.dragged() {
        let movement = response.drag_delta();
        delta = (movement.x - movement.y) / 145.;
    }
    if response.has_focus() {
        delta += ui.input(|i| {
            let plus = i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::ArrowRight);
            let minus = i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::ArrowLeft);
            (i32::from(plus) - i32::from(minus)) as f32 * 0.01
        });
    }
    if delta != 0. {
        if ui.input(|i| i.modifiers.shift) {
            delta *= 0.1;
        }
        let last = if response.dragged() {
            ui.data(|d| d.get_temp::<f64>(response.id))
                .unwrap_or(*position)
        } else {
            *position
        };
        *position = (last + f64::from(delta)).clamp(0., 1.);
        ui.data_mut(|d| d.insert_temp(response.id, *position));
        response.mark_changed();
    }
    let p = ui.painter();
    let center = rect.center();
    let direction = |fraction: f32| Vec2::angled((0.75 + 1.5 * fraction) * std::f32::consts::PI);
    p.circle_filled(center, 14., Color32::from_rgb(15, 20, 28));
    p.circle_filled(center, 11., Color32::from_rgb(57, 66, 79));
    let arc = |end: f32, color| {
        let points = (0..=32)
            .map(|i| center + direction(i as f32 / 32. * end) * 16.)
            .collect();
        p.add(egui::Shape::line(points, (2., color)));
    };
    arc(1., Color32::from_gray(82));
    arc(*position as f32, color);
    let pointer = direction(*position as f32);
    p.line_segment(
        [center + pointer * 4., center + pointer * 11.],
        (
            2.,
            if response.hovered() || response.has_focus() {
                Color32::WHITE
            } else {
                color
            },
        ),
    );
    response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), *position, label));
    response.on_hover_text(
        "Drag up or right to increase. Hold Shift for fine adjustment. Click the number to type.",
    )
}

pub(crate) fn cutoff(ui: &mut egui::Ui, hz: &mut f64) {
    let (min, max) = ToneFilter::CUTOFF_HZ.into_inner();
    let decades = (max / min).log10();
    let mut position = (*hz / min).log10() / decades;
    if dial(ui, &mut position, theme::TUNING, "Cutoff").changed() {
        *hz = (min * 10f64.powf(decades * position)).clamp(min, max);
    }
    ui.vertical(|ui| {
        ui.set_width(68.);
        ui.colored_label(theme::TUNING, "Cutoff");
        ui.add(
            egui::DragValue::new(hz)
                .range(ToneFilter::CUTOFF_HZ)
                .suffix(" Hz")
                .speed(1.),
        );
    });
}

pub(crate) fn body(ui: &mut egui::Ui, amount: &mut u8) {
    let mut position = f64::from(*amount) / 100.;
    if dial(ui, &mut position, theme::DYNAMICS, "Body resonance").changed() {
        *amount = (position * 100.).round() as u8;
    }
    ui.vertical(|ui| {
        ui.colored_label(theme::DYNAMICS, "Body resonance")
            .on_hover_text(
                "All voices excite a shared resonant body after the tone filter. Zero bypasses it.",
            );
        ui.add(egui::DragValue::new(amount).range(0..=100).suffix("%"));
    });
}

pub(crate) fn amplitude(ui: &mut egui::Ui, amount: &mut f64) {
    let max = crate::config::MAX_SYNTH_AMPLITUDE;
    let mut position = *amount / max;
    if dial(ui, &mut position, theme::LEVEL, "Amplitude").changed() {
        *amount = position * max;
    }
    ui.vertical(|ui| {
        ui.colored_label(theme::LEVEL, "Amplitude");
        ui.add(
            egui::DragValue::new(amount)
                .range(0.0..=max)
                .max_decimals(4)
                .speed(0.001),
        );
    });
}

pub(crate) fn gain(ui: &mut egui::Ui, amount: &mut f32) {
    let max = engine::oscillator::OscillatorMix::MAX_GAIN;
    let mut position = f64::from(*amount / max);
    if dial(ui, &mut position, theme::LEVEL, "Gain").changed() {
        *amount = position as f32 * max;
    }
    ui.allocate_ui_with_layout(
        vec2(61., 42.),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ui.label(egui::RichText::new("Gain").size(11.).color(theme::LEVEL))
                .on_hover_text("Scale the combined oscillators. Values above 1 can clip.");
            ui.add_sized(
                [61., 25.],
                egui::DragValue::new(amount)
                    .range(0.0..=max)
                    .prefix("×")
                    .speed(0.001)
                    .max_decimals(5),
            );
        },
    );
}
