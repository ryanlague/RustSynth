//! Shared controls for mixer cards and the sound and drum editors.
use crate::{config, envelope::Adsr};
use eframe::egui;

pub(crate) fn mode(ui: &mut egui::Ui, env: &mut Adsr) {
    let mut second = env.second_decay();
    ui.selectable_value(&mut second.enabled, false, "ADSR")
        .on_hover_text("Decay directly to sustain");
    ui.selectable_value(&mut second.enabled, true, "ADDSR")
        .on_hover_text("Decay to an intermediate level, then to sustain");
    if second.enabled && second.start_level < env.sustain_level() {
        second.start_level = (1. + env.sustain_level()) / 2.;
    }
    *env = env.with_second_decay(second);
}

pub(crate) fn sliders(ui: &mut egui::Ui, env: &mut Adsr) {
    let mut attack = env.attack_sec();
    let mut decay = env.decay_sec();
    let mut second = env.second_decay();
    let mut sustain = env.sustain_level();
    let mut release = env.release_sec();

    seconds(ui, "Attack", &mut attack, config::MAX_ATTACK_SEC);
    let label = if second.enabled { "Decay 1" } else { "Decay" };
    seconds(ui, label, &mut decay, config::MAX_DECAY_SEC);
    if second.enabled {
        ui.add(
            egui::Slider::new(&mut second.start_level, sustain..=1.)
                .text("D1 level")
                .max_decimals(3),
        )
        .on_hover_text("Level where the first decay ends and the second begins");
        seconds(
            ui,
            "Decay 2",
            &mut second.duration_sec,
            config::MAX_SECOND_DECAY_SEC,
        );
    }
    let max_sustain = if second.enabled {
        second.start_level
    } else {
        1.
    };
    ui.add(
        egui::Slider::new(&mut sustain, 0.0..=max_sustain)
            .text("Sustain")
            .max_decimals(3),
    );
    seconds(ui, "Release", &mut release, config::MAX_RELEASE_SEC);
    *env = Adsr::new(attack, decay, sustain, release).with_second_decay(second);
}

fn seconds(ui: &mut egui::Ui, label: &str, value: &mut f64, max: f64) {
    ui.add(
        egui::Slider::new(value, 0.0..=max)
            .text(label)
            .suffix(" s")
            .max_decimals(3),
    );
}

pub(crate) fn graph(ui: &mut egui::Ui, env: Adsr, color: egui::Color32) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 80.), egui::Sense::hover());
    let bounds = rect.shrink(6.);
    ui.painter()
        .rect_filled(rect, 5., egui::Color32::from_gray(20));

    let attack = env.attack_sec();
    let first_end = attack + env.decay_sec();
    let second = env.second_decay();
    let sustain = env.sustain_level();
    let sustain_start = first_end
        + if second.enabled {
            second.duration_sec
        } else {
            0.
        };
    let note_off = sustain_start + 0.4;
    let end = note_off + env.release_sec();
    let point = |time: f64, level: f64| {
        egui::pos2(
            bounds.left() + bounds.width() * (time / end) as f32,
            bounds.bottom() - bounds.height() * level as f32,
        )
    };
    let mut path = vec![point(0., 0.), point(attack, 1.)];
    if second.enabled {
        path.push(point(first_end, second.start_level));
    }
    path.extend([
        point(sustain_start, sustain),
        point(note_off, sustain),
        point(end, 0.),
    ]);
    ui.painter().line(path, (2., color));
}
