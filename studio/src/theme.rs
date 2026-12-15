//! Shared Studio surfaces and parameter colors.
use eframe::egui::{self, Color32};

pub const PANEL: Color32 = Color32::from_rgb(32, 38, 47);
pub const LEVEL: Color32 = Color32::from_rgb(96, 210, 182);
pub const TUNING: Color32 = Color32::from_rgb(136, 192, 255);
pub const DYNAMICS: Color32 = Color32::from_rgb(249, 192, 102);
pub const ENVELOPE: Color32 = Color32::from_rgb(199, 164, 255);

pub fn install(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::from_rgb(21, 26, 33);
    v.window_fill = PANEL;
    v.faint_bg_color = Color32::from_rgb(27, 33, 41);
    v.extreme_bg_color = Color32::from_rgb(15, 20, 27);
    v.selection.bg_fill = Color32::from_rgb(30, 99, 91);
    v.selection.stroke = egui::Stroke::new(1_f32, LEVEL);
    v.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(199, 209, 222);
    v.widgets.noninteractive.bg_stroke.color = Color32::from_rgb(58, 68, 83);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(49, 58, 72);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(62, 78, 94);
    ctx.set_visuals(v);
}

pub fn panel(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::group(ui.style())
        .fill(PANEL)
        .corner_radius(9)
        .inner_margin(9)
}
