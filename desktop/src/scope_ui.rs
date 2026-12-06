//! Reusable oscilloscope renderer: accepts a sample slice from any audio source.
use crate::config;
use eframe::egui;

#[derive(Clone, Copy)]
pub(crate) struct ScopeView {
    gain: f32,
    height: f32,
}
impl Default for ScopeView {
    fn default() -> Self {
        Self::new(config::SCOPE_DISPLAY_GAIN, config::SCOPE_DISPLAY_HEIGHT)
    }
}
impl ScopeView {
    pub fn new(gain: f32, height: f32) -> Self {
        assert!(
            gain.is_finite() && gain >= 0.0,
            "Display gain must be finite and nonnegative"
        );
        assert!(
            height.is_finite() && height > 0.0,
            "Display height must be finite and positive"
        );
        Self { gain, height }
    }
    pub fn show(self, ui: &mut egui::Ui, samples: &[f32]) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), self.height),
            egui::Sense::hover(),
        );
        ui.painter().line_segment(
            [rect.left_center(), rect.right_center()],
            ui.visuals().widgets.noninteractive.bg_stroke,
        );
        if samples.is_empty() {
            return response;
        }
        // Display clipping never alters the captured samples or their audio source.
        let y = |sample: f32| {
            let sample = if sample.is_finite() { sample } else { 0.0 };
            rect.center().y - (sample * self.gain).clamp(-1.0, 1.0) * rect.height() * 0.45
        };
        let points = if samples.len() == 1 {
            vec![
                egui::pos2(rect.left(), y(samples[0])),
                egui::pos2(rect.right(), y(samples[0])),
            ]
        } else {
            samples
                .iter()
                .enumerate()
                .map(|(index, sample)| {
                    egui::pos2(
                        egui::lerp(
                            rect.left()..=rect.right(),
                            index as f32 / (samples.len() - 1) as f32,
                        ),
                        y(*sample),
                    )
                })
                .collect()
        };
        ui.painter().add(egui::Shape::line(
            points,
            egui::Stroke::new(2.0_f32, ui.visuals().selection.bg_fill),
        ));
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn renderer_accepts_empty_single_and_nonfinite_samples_without_modifying_them() {
        let ctx = egui::Context::default();
        for samples in [vec![], vec![0.25], vec![0.0, f32::NAN, 0.5]] {
            let before = samples.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
            let output = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ScopeView::new(2.0, 100.0).show(ui, &samples);
                });
            });
            assert_eq!(
                before,
                samples.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
            for shape in output.shapes {
                if let egui::Shape::Path(path) = shape.shape {
                    assert!(
                        path.points
                            .iter()
                            .all(|p| p.x.is_finite() && p.y.is_finite())
                    );
                }
            }
        }
    }
}
