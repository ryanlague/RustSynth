//! Temporary listening controls. Only the preview receives the adjusted copy.
use super::{SynthSettings, config, egui};

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct LayerMonitor {
    solo: [bool; config::MAX_OSCILLATORS],
    mute: [bool; config::MAX_OSCILLATORS],
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Audibility {
    #[default]
    Normal,
    Solo,
    Muted,
}

impl LayerMonitor {
    pub(super) fn audibility(&self, index: usize) -> Audibility {
        if self.solo[index] {
            Audibility::Solo
        } else if self.mute[index] || self.solo.contains(&true) {
            Audibility::Muted
        } else {
            Audibility::Normal
        }
    }

    pub fn active(&self) -> bool {
        self.solo.contains(&true) || self.mute.contains(&true)
    }

    pub fn preview(&self, mut sound: SynthSettings) -> SynthSettings {
        if !self.active() {
            return sound;
        }
        let bank = &mut sound.oscillators;
        for (i, layer) in bank.active_mut().iter_mut().enumerate() {
            if self.audibility(i) == Audibility::Muted {
                layer.preview_muted = true;
            }
        }
        sound
    }

    pub(super) fn remove(&mut self, index: usize) {
        for flags in [&mut self.solo, &mut self.mute] {
            flags[index..].rotate_left(1);
            flags[config::MAX_OSCILLATORS - 1] = false;
        }
    }

    pub(super) fn buttons(&mut self, ui: &mut egui::Ui, index: usize) {
        let solo = &mut self.solo[index];
        let mute = &mut self.mute[index];
        // The row places actions from the right edge inward.
        let mut button = |label, selected: &mut bool, color, tooltip: &str| {
            ui.visuals_mut().selection.bg_fill = color;
            ui.toggle_value(selected, label)
                .on_hover_text(tooltip)
                .changed()
        };
        if button(
            "M",
            mute,
            egui::Color32::from_rgb(153, 66, 65),
            "Mute this oscillator in previews",
        ) && *mute
        {
            *solo = false;
        }
        if button(
            "S",
            solo,
            egui::Color32::from_rgb(146, 96, 18),
            "Solo this oscillator in previews",
        ) && *solo
        {
            *mute = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::InstrumentKind;

    #[test]
    fn monitoring_preserves_the_patch_and_relative_levels() {
        let patch = InstrumentKind::Piano.preset().settings;
        let saved = serde_json::to_vec(&patch).unwrap();
        let mut monitor = LayerMonitor::default();
        monitor.solo[1] = true;
        monitor.solo[2] = true;
        assert!(monitor.audibility(0) == Audibility::Muted);
        assert!(monitor.audibility(1) == Audibility::Solo);
        let mix = monitor.preview(patch).oscillators;
        assert_eq!(mix.active().iter().filter(|l| !l.preview_muted).count(), 2);
        assert_eq!(
            serde_json::to_value(mix).unwrap(),
            serde_json::to_value(patch.oscillators).unwrap()
        );
        monitor.remove(0);
        assert!(monitor.solo[0] && monitor.solo[1] && !monitor.solo[2]);
        monitor = LayerMonitor::default();
        monitor.mute[0] = true;
        assert!(monitor.audibility(0) == Audibility::Muted);
        assert!(monitor.audibility(1) == Audibility::Normal);
        let mix = monitor.preview(patch).oscillators;
        assert!(mix.active()[0].preview_muted);
        assert_eq!(&mix.active()[1..], &patch.oscillators.active()[1..]);
        assert_eq!(serde_json::to_vec(&patch).unwrap(), saved);
    }
}
