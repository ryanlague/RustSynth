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

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Stage {
    Attack,
    Decay,
    Second,
    Sustain,
    Release,
}
use Stage::*;

impl Stage {
    fn description(self, double: bool) -> (&'static str, &'static str) {
        match self {
            Attack => ("Attack", ATTACK),
            Decay if double => ("Decay 1", DECAY_1),
            Decay => ("Decay", DECAY),
            Second => ("Decay 2", DECAY_2),
            Sustain => ("Sustain", SUSTAIN),
            Release => ("Release", RELEASE),
        }
    }

    fn adjust(self, env: &mut Adsr, delta: egui::Vec2) {
        let mut second = env.second_decay();
        let mut attack = env.attack_sec();
        let mut decay = env.decay_sec();
        let mut sustain = env.sustain_level();
        let mut release = env.release_sec();
        let time = |current: f64, max: f64| {
            if delta.x == 0. {
                return current;
            }
            ((current / max).sqrt() + f64::from(delta.x))
                .clamp(0., 1.)
                .powi(2)
                * max
        };
        let level = |value: f64| value - f64::from(delta.y);
        match self {
            Attack => attack = time(attack, config::MAX_ATTACK_SEC),
            Decay => {
                decay = time(decay, config::MAX_DECAY_SEC);
                if second.enabled {
                    second.start_level = level(second.start_level).clamp(sustain, 1.);
                } else {
                    sustain = level(sustain).clamp(0., 1.);
                }
            }
            Second => {
                second.duration_sec = time(second.duration_sec, config::MAX_SECOND_DECAY_SEC);
                sustain = level(sustain).clamp(0., second.start_level);
            }
            Sustain => {
                sustain = level(sustain).clamp(
                    0.,
                    if second.enabled {
                        second.start_level
                    } else {
                        1.
                    },
                )
            }
            Release => release = time(release, config::MAX_RELEASE_SEC),
        }
        *env = Adsr::new(attack, decay, sustain, release)
            .with_second_decay(second)
            .with_soft_attack_ms(env.soft_attack_ms());
    }
}

pub(crate) fn sliders(ui: &mut egui::Ui, env: &mut Adsr) -> Option<Stage> {
    let mut attack = env.attack_sec();
    let mut soft = env.soft_attack_ms();
    let mut decay = env.decay_sec();
    let mut second = env.second_decay();
    let mut sustain = env.sustain_level();
    let mut release = env.release_sec();
    let mut hovered = None;
    let mut slider = |stage, widget: egui::Slider<'_>, help: &str| {
        let response = ui.add(widget).on_hover_text(help);
        if response.hovered() || response.dragged() {
            hovered = Some(stage);
        }
    };
    fn seconds<'a>(value: &'a mut f64, max: f64, label: &'static str) -> egui::Slider<'a> {
        egui::Slider::new(value, 0.0..=max)
            .text(label)
            .suffix(" s")
            .max_decimals(3)
    }
    slider(
        Attack,
        seconds(&mut attack, config::MAX_ATTACK_SEC, "Attack"),
        ATTACK,
    );
    slider(
        Attack,
        egui::Slider::new(&mut soft, 0..=Adsr::MAX_SOFT_ATTACK_MS)
            .text("Soft attack")
            .suffix(" ms"),
        "Extra attack time for soft notes. Full velocity uses the Attack time shown above.",
    );
    let (label, help) = Decay.description(second.enabled);
    slider(
        Decay,
        seconds(&mut decay, config::MAX_DECAY_SEC, label),
        help,
    );
    if second.enabled {
        slider(
            Decay,
            egui::Slider::new(&mut second.start_level, sustain..=1.)
                .text("D1 level")
                .max_decimals(3),
            "The volume where Decay 1 ends and Decay 2 begins. It must be at least as high as Sustain.",
        );
        slider(
            Second,
            seconds(
                &mut second.duration_sec,
                config::MAX_SECOND_DECAY_SEC,
                "Decay 2",
            ),
            DECAY_2,
        );
    }
    let max = if second.enabled {
        second.start_level
    } else {
        1.
    };
    slider(
        Sustain,
        egui::Slider::new(&mut sustain, 0.0..=max)
            .text("Sustain")
            .max_decimals(3),
        SUSTAIN,
    );
    slider(
        Release,
        seconds(&mut release, config::MAX_RELEASE_SEC, "Release"),
        RELEASE,
    );
    *env = Adsr::new(attack, decay, sustain, release)
        .with_second_decay(second)
        .with_soft_attack_ms(soft);
    hovered
}

pub(crate) fn graph(ui: &mut egui::Ui, env: &mut Adsr, highlight: Option<Stage>) {
    use crate::theme::{DYNAMICS, ENVELOPE};
    use egui::{Color32, pos2, vec2};
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 98.), egui::Sense::hover());
    let bounds = rect.shrink(10.);
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 6., Color32::from_rgb(18, 22, 31));
    for i in 0..=4 {
        p.hline(
            bounds.x_range(),
            bounds.top() + bounds.height() * i as f32 / 4.,
            (1., Color32::from_white_alpha(18)),
        );
    }
    let second = env.second_decay();
    let sustain = env.sustain_level();
    // Square-root time gives short attacks space. Each timed stage can use
    // one lane, leaving the remaining space for the held part of the note.
    let lane = bounds.width() / if second.enabled { 5. } else { 4. };
    let min_width = 19_f32.min(lane * 0.5);
    let travel = (lane - min_width).max(1.);
    let width = |seconds: f64, max: f64| min_width + (seconds / max).sqrt() as f32 * travel;
    let stages = [
        (Attack, width(env.attack_sec(), config::MAX_ATTACK_SEC), 1.),
        (
            Decay,
            width(env.decay_sec(), config::MAX_DECAY_SEC),
            if second.enabled {
                second.start_level
            } else {
                sustain
            },
        ),
        (
            Second,
            width(second.duration_sec, config::MAX_SECOND_DECAY_SEC),
            sustain,
        ),
        (Sustain, 0., sustain),
        (
            Release,
            width(env.release_sec(), config::MAX_RELEASE_SEC),
            0.,
        ),
    ];
    let mut start = bounds.left_bottom();
    for (stage, width, level) in stages {
        if stage == Second && !second.enabled {
            continue;
        }
        let end = pos2(
            if stage == Sustain {
                bounds.right() - lane
            } else {
                start.x + width
            },
            bounds.bottom() - level as f32 * bounds.height(),
        );
        let handle = ui.interact(
            egui::Rect::from_center_size(end, vec2(17., 17.)),
            response.id.with(stage as u8),
            egui::Sense::drag(),
        );
        let cursor = match stage {
            Attack | Release => egui::CursorIcon::ResizeHorizontal,
            Sustain => egui::CursorIcon::ResizeVertical,
            _ => egui::CursorIcon::Move,
        };
        let handle = handle.on_hover_cursor(cursor);
        if handle.dragged() {
            let mut delta = handle.drag_delta() / vec2(travel, bounds.height());
            if ui.input(|i| i.modifiers.shift) {
                delta *= 0.1;
            }
            stage.adjust(env, delta);
        }
        let over = handle.hovered()
            || handle.dragged()
            || response
                .hover_pos()
                .is_some_and(|pos| pos.x >= start.x && pos.x < end.x);
        let active = highlight == Some(stage) || over;
        let color = if active { DYNAMICS } else { ENVELOPE };
        p.line_segment([start, end], (if active { 3. } else { 2. }, color));
        p.circle_filled(end, if active { 5. } else { 3.5 }, color);
        if over {
            let (title, help) = stage.description(second.enabled);
            let target = if handle.hovered() {
                handle
            } else {
                response.clone()
            };
            target.on_hover_ui_at_pointer(|ui|{
                ui.strong(title);
                ui.label(help);
                ui.weak("Drag points horizontally for time, vertically for level. Shift adjusts finely.");
            });
        }
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;

    #[test]
    fn graph_handles_preserve_valid_levels_and_other_controls() {
        let mut env = Adsr::new(0., 0.3, 0.4, 0.1).with_soft_attack_ms(8);
        Attack.adjust(&mut env, vec2(0.5, 0.));
        assert_eq!(env.attack_sec(), config::MAX_ATTACK_SEC / 4.);
        Decay.adjust(&mut env, vec2(0., -1.));
        assert_eq!(env.sustain_level(), 1.);
        assert_eq!(env.decay_sec(), 0.3);
        env = env.with_second_decay(crate::envelope::SecondDecay {
            enabled: true,
            start_level: 1.,
            duration_sec: 0.1,
        });
        Second.adjust(&mut env, vec2(1., 0.6));
        assert_eq!(
            env.second_decay().duration_sec,
            config::MAX_SECOND_DECAY_SEC
        );
        Decay.adjust(&mut env, vec2(0., 1.));
        assert_eq!(env.second_decay().start_level, env.sustain_level());
        Release.adjust(&mut env, vec2(-1., 0.));
        assert_eq!(env.release_sec(), 0.);
        assert_eq!(env.soft_attack_ms(), 8);
        env.validate().unwrap();
    }
}
