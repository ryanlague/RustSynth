//! Battery indicators shared by physical and simulated rings.
use super::{COUNT, Color, Frame, shade};

// Linear green intensity at 1% through 10%. Keep red at full strength throughout.
const LOW_BATTERY_GREEN: [u8; 10] = [0, 1, 2, 4, 8, 23, 52, 96, 154, 225];
const LOW_BATTERY_PERCENT: u8 = LOW_BATTERY_GREEN.len() as u8;

#[derive(Clone, Copy, Default)]
pub enum BatteryStatus {
    #[default]
    Normal,
    Low {
        percent: u8,
    },
    Charging {
        percent: u8,
    },
}

impl BatteryStatus {
    /// A connected charger takes priority over the low-battery warning.
    pub fn from_level(percent: u8, charging: bool) -> Self {
        if charging {
            Self::Charging { percent }
        } else if percent <= LOW_BATTERY_PERCENT {
            Self::Low { percent }
        } else {
            Self::Normal
        }
    }

    pub fn indicate(self, frame: &mut Frame, seconds: f32) {
        const GREEN: Color = [6, 255, 48];
        match self {
            Self::Normal | Self::Low { percent: 0 } => {}
            Self::Low { percent } => {
                // Pixel zero is noon. Empty the right half from the top down.
                let right = &mut frame[..COUNT / 2];
                let level = percent.min(LOW_BATTERY_PERCENT);
                let lit = right.len() * usize::from(level) / usize::from(LOW_BATTERY_PERCENT);
                let start = right.len() - lit;

                let green = LOW_BATTERY_GREEN[usize::from(level - 1)];
                right[start..].fill([255, green, 0]);
            }
            Self::Charging { percent: 100.. } => frame.fill(GREEN),
            Self::Charging { percent } => {
                // Show a heartbeat even at zero. Reserve the last LED for a full charge.
                let lit = (COUNT * usize::from(percent) / 100).max(1);
                let pulse = 0.58 - 0.42 * (seconds * std::f32::consts::PI).cos();
                frame[..lit].fill(shade(GREEN, pulse));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::ring::{BANDMATE_COLOR, CONDUCTOR_COLOR};

    #[test]
    fn low_battery_meter_drains_down_the_right_side() {
        for (percent, start, green) in [
            (11, 12, 0),
            (10, 0, 225),
            (9, 2, 154),
            (5, 6, 8),
            (1, 11, 0),
            (0, 12, 0),
        ] {
            let mut frame = [BANDMATE_COLOR; COUNT];
            BatteryStatus::from_level(percent, false).indicate(&mut frame, 0.);
            let mut expected = [BANDMATE_COLOR; COUNT];
            expected[start..12].fill([255, green, 0]);
            assert_eq!(frame, expected, "at {percent}%");
        }
    }

    #[test]
    fn battery_warning_stays_distinct_from_both_playback_colors() {
        for percent in 1..=LOW_BATTERY_PERCENT {
            for role in [CONDUCTOR_COLOR, BANDMATE_COLOR] {
                let mut frame = [role; COUNT];
                BatteryStatus::from_level(percent, false).indicate(&mut frame, 0.);
                let [r, g, b] = frame[COUNT / 2 - 1];
                assert!(r > g && r > b);
                assert!(role[0] < role[1] && role[0] < role[2]);
                assert_eq!(frame[COUNT / 2], role);
            }
        }
    }

    #[test]
    fn low_battery_meter_fades_from_yellow_to_strong_red_by_five_percent() {
        let mut previous = u8::MAX;
        for percent in (1..=LOW_BATTERY_PERCENT).rev() {
            let mut frame = [BANDMATE_COLOR; COUNT];
            BatteryStatus::from_level(percent, false).indicate(&mut frame, 0.);
            let [red, green, blue] = frame[COUNT / 2 - 1];
            assert_eq!((red, blue), (255, 0));
            assert!(green < previous);
            if percent <= 5 {
                assert!(green <= 10);
            }
            previous = green;
        }
        assert_eq!(previous, 0);
    }

    #[test]
    fn charging_arc_tracks_charge_and_preserves_the_remaining_pixels() {
        for (percent, lit) in [(0, 1), (25, 6), (50, 12), (75, 18), (99, 23), (100, 24)] {
            let meter = BatteryStatus::from_level(percent, true);
            let mut frame = [BANDMATE_COLOR; COUNT];
            meter.indicate(&mut frame, 0.);
            let dim = frame[0];
            assert!(dim[1] > dim[2]);
            assert!(frame[..lit].iter().all(|&p| p == dim));
            assert!(frame[lit..].iter().all(|&p| p == BANDMATE_COLOR));
            meter.indicate(&mut frame, 1.);
            assert_eq!(frame[0] == dim, percent == 100);
        }
    }
}
