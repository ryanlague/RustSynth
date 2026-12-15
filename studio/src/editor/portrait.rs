//! Scalable bird badges shared by the character and lineup views.
use eframe::egui::{self, Color32, Shape, Stroke, vec2};
use rust_synth_engine::storage::characters::Profile;

pub(super) fn show(ui: &mut egui::Ui, profile: &Profile, size: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    response.on_hover_text(&profile.name);
    let p = ui.painter_at(rect);
    let scale = size / 48.;
    let at = |x, y| rect.min + vec2(x, y) * scale;
    let rgb = Color32::from_rgb;
    let ink = rgb(22, 32, 45);
    let cream = rgb(255, 237, 193);
    let gold = rgb(255, 184, 69);
    let (coat, breast, wing) = match profile.id {
        1 => (rgb(105, 114, 127), rgb(248, 115, 63), rgb(63, 75, 94)), // Robin
        2 => (rgb(200, 139, 94), cream, rgb(129, 76, 55)),             // Wren
        3 => (gold, rgb(255, 222, 106), ink),                          // Finch
        4 => (rgb(197, 153, 106), cream, rgb(109, 83, 72)),            // Lark
        5 => (rgb(155, 100, 72), rgb(222, 206, 180), rgb(98, 59, 46)), // Sparrow
        6 => (rgb(71, 145, 145), rgb(122, 105, 185), rgb(47, 65, 91)), // Starling
        7 => (rgb(50, 59, 75), rgb(255, 152, 37), ink),                // Oriole
        8 => (rgb(161, 124, 101), cream, rgb(99, 82, 76)),             // Thrush
        9 => (rgb(178, 147, 135), rgb(244, 120, 126), rgb(114, 89, 88)), // Linnet
        10 => (rgb(141, 108, 165), rgb(255, 215, 172), rgb(82, 59, 113)), // Nightingale
        id => (
            egui::ecolor::Hsva::new((f32::from(id) * 0.618).fract(), 0.58, 0.9, 1.).into(),
            cream,
            ink,
        ),
    };
    let circle = |x, y, r, color| {
        p.circle_filled(at(x, y), r * scale, color);
    };
    let tri = |a, b, c, color| {
        p.add(Shape::convex_polygon(vec![a, b, c], color, Stroke::NONE));
    };
    circle(24., 24., 24., ink);
    p.circle_stroke(at(24., 24.), 23., (scale, breast.gamma_multiply(0.6)));
    let tail = if profile.id == 2 { 12. } else { 31. };
    tri(at(4., tail), at(20., 25.), at(16., 35.), wing);
    circle(23., 27., 12., coat);
    circle(26., 29., 10., breast);
    tri(at(34., 16.), at(44., 20.), at(34., 22.), gold);
    circle(28., 18., 9., coat);
    match profile.id {
        4 => tri(at(21., 16.), at(18., 5.), at(30., 12.), coat),
        5 => circle(30., 20., 5., ink),
        9 => circle(30., 12., 4., breast),
        2 | 8 => {
            p.line_segment([at(24., 15.), at(34., 13.)], (2. * scale, cream));
        }
        _ => {}
    }
    circle(31., 17., 2.6, Color32::BLACK);
    circle(31.6, 16.2, 0.9, Color32::WHITE);
    circle(18., 26., 7., wing);
    tri(at(7., 33.), at(14., 21.), at(23., 31.), wing);
    p.line_segment([at(12., 29.), at(20., 26.)], (1.5 * scale, coat));
    if matches!(profile.id, 6 | 8) {
        for (x, y) in [(27., 29.), (31., 28.), (29., 33.), (25., 35.)] {
            circle(x, y, 1., if profile.id == 8 { wing } else { cream });
        }
    }
}
