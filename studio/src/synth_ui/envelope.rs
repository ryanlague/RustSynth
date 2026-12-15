//! Shared controls for mixer cards and the sound and drum editors.
use crate::{config, envelope::Adsr};
use eframe::egui;

pub(crate) const HELP: &str =
    "The envelope shapes a note’s volume from the moment you press a key until it fades out.";
const ATTACK: &str =
    "How long the note takes to rise from silence to its peak. Shorter attacks sound sharper.";
const DECAY: &str = "How long the volume takes to fall from the peak to the sustain level.";
const DECAY_1: &str = "How long the volume takes to fall from the peak to the D1 level.";
const DECAY_2: &str = "How long the volume takes to fall from the D1 level to the sustain level.";
const SUSTAIN: &str = "The level the envelope holds after decay while you keep the key down. 0.5 means half the peak amplitude.";
const RELEASE: &str =
    "How long the note takes to fade from its current level to silence after you release the key.";

pub(crate) fn mode(ui: &mut egui::Ui, env: &mut Adsr) {
    let mut second = env.second_decay();
    ui.selectable_value(&mut second.enabled, false, "ADSR")
        .on_hover_text(
            "Attack, decay, sustain and release. The volume falls to sustain in one stage.",
        );
    ui.selectable_value(&mut second.enabled, true, "ADDSR")
        .on_hover_text(
            "Two decay stages let you shape an initial drop followed by a slower fade to sustain.",
        );
    if second.enabled && second.start_level < env.sustain_level() {
        second.start_level = (1. + env.sustain_level()) / 2.;
    }
    *env = env.with_second_decay(second);
}

pub(crate) fn sliders(ui: &mut egui::Ui, env: &mut Adsr) {
    let mut attack = env.attack_sec();
    let mut soft_attack = env.soft_attack_ms();
    let mut decay = env.decay_sec();
    let mut second = env.second_decay();
    let mut sustain = env.sustain_level();
    let mut release = env.release_sec();

    seconds(ui, "Attack", &mut attack, config::MAX_ATTACK_SEC, ATTACK);
    ui.add(
        egui::Slider::new(&mut soft_attack, 0..=Adsr::MAX_SOFT_ATTACK_MS)
            .text("Soft attack")
            .suffix(" ms"),
    )
    .on_hover_text(
        "Extra attack time for soft notes. Full velocity uses the Attack time shown above.",
    );
    let (label, help) = if second.enabled {
        ("Decay 1", DECAY_1)
    } else {
        ("Decay", DECAY)
    };
    seconds(ui, label, &mut decay, config::MAX_DECAY_SEC, help);
    if second.enabled {
        ui.add(
            egui::Slider::new(&mut second.start_level, sustain..=1.)
                .text("D1 level")
                .max_decimals(3),
        )
        .on_hover_text("The volume where Decay 1 ends and Decay 2 begins. It must be at least as high as Sustain.");
        seconds(
            ui,
            "Decay 2",
            &mut second.duration_sec,
            config::MAX_SECOND_DECAY_SEC,
            DECAY_2,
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
    )
    .on_hover_text(SUSTAIN);
    seconds(
        ui,
        "Release",
        &mut release,
        config::MAX_RELEASE_SEC,
        RELEASE,
    );
    *env = Adsr::new(attack, decay, sustain, release)
        .with_second_decay(second)
        .with_soft_attack_ms(soft_attack);
}

fn seconds(ui: &mut egui::Ui, label: &str, value: &mut f64, max: f64, help: &str) {
    ui.add(
        egui::Slider::new(value, 0.0..=max)
            .text(label)
            .suffix(" s")
            .max_decimals(3),
    )
    .on_hover_text(help);
}

pub(crate) fn graph(ui: &mut egui::Ui, env: Adsr, color: egui::Color32) {
    let (rect, response) =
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

    if let Some(pos) = response.hover_pos() {
        let time = f64::from(((pos.x - bounds.left()) / bounds.width()).clamp(0., 1.)) * end;
        let (stage, help) = if time < attack {
            ("Attack", ATTACK)
        } else if time < first_end {
            if second.enabled {
                ("Decay 1", DECAY_1)
            } else {
                ("Decay", DECAY)
            }
        } else if time < sustain_start {
            ("Decay 2", DECAY_2)
        } else if time < note_off {
            ("Sustain", SUSTAIN)
        } else {
            ("Release", RELEASE)
        };
        response.on_hover_ui_at_pointer(|ui| {
            ui.strong(stage);
            ui.label(help);
        });
    }
}
