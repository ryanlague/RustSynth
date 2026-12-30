//! Battery indicators shared by physical and simulated rings.
use super::{COUNT, Frame, shade};
use crate::config::ring::{
    CHARGE_AMPLITUDE, CHARGE_PERIOD_SEC, CHARGING_COLOR, LOW_BATTERY_GREEN, LOW_BATTERY_PERCENT,
};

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
        match self {
            Self::Normal | Self::Low { percent: 0 } => {}
            Self::Low { percent } => {
                // Pixel zero is noon. Empty the right half from the top down.
                let right = &mut frame[..COUNT / 2];
                let level = percent.min(LOW_BATTERY_PERCENT);
                let lit = right.len() * usize::from(level) / usize::from(LOW_BATTERY_PERCENT);
                let start = right.len() - lit.max(1);

                let green = LOW_BATTERY_GREEN[usize::from(level - 1)];
                right[start..].fill([255, green, 0]);
            }
            Self::Charging { percent: 100.. } => frame.fill(CHARGING_COLOR),
            Self::Charging { percent } => {
                // Show a heartbeat even at zero. Reserve the last LED for a full charge.
                let lit = (COUNT * usize::from(percent) / 100).max(1);
                let phase = seconds * (std::f32::consts::TAU / CHARGE_PERIOD_SEC);
                let pulse = (1. - CHARGE_AMPLITUDE) - CHARGE_AMPLITUDE * phase.cos();
                frame[..lit].fill(shade(CHARGING_COLOR, pulse));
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
        for percent in 0..=LOW_BATTERY_PERCENT + 1 {
            let mut frame = [BANDMATE_COLOR; COUNT];
            BatteryStatus::from_level(percent, false).indicate(&mut frame, 0.);
            if percent == 0 || percent > LOW_BATTERY_PERCENT {
                assert_eq!(frame, [BANDMATE_COLOR; COUNT]);
                continue;
            }

            let half = COUNT / 2;
            let fraction = f32::from(percent) / f32::from(LOW_BATTERY_PERCENT);
            let lit = (half as f32 * fraction).floor().max(1.) as usize;
            let green = LOW_BATTERY_GREEN[usize::from(percent - 1)];
            let mut expected = [BANDMATE_COLOR; COUNT];
            expected[half - lit..half].fill([255, green, 0]);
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
            if percent == LOW_BATTERY_PERCENT {
                assert!(green > 200);
            }
            if percent <= 5 {
                assert!(green <= 10);
            }
            previous = green;
        }
        assert_eq!(previous, 0);
    }

    #[test]
    fn charging_arc_tracks_charge_and_preserves_the_remaining_pixels() {
        for (percent, lit) in [
            (0, 1),
            (25, COUNT / 4),
            (50, COUNT / 2),
            (75, COUNT * 3 / 4),
            (99, COUNT * 99 / 100),
            (100, COUNT),
        ] {
            let meter = BatteryStatus::from_level(percent, true);
            let mut frame = [BANDMATE_COLOR; COUNT];
            meter.indicate(&mut frame, 0.);
            let dim = frame[0];
            assert!(dim[1] > dim[2]);
            assert!(frame[..lit].iter().all(|&p| p == dim));
            assert!(frame[lit..].iter().all(|&p| p == BANDMATE_COLOR));
            meter.indicate(&mut frame, CHARGE_PERIOD_SEC / 2.);
            assert_eq!(frame[0] == dim, percent == 100);
        }
    }
}
