//! Per-strike pitch motion. All periodic layers share one frequency multiplier.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PitchMotion {
    pub vibrato_cents: u8,
    pub rate_hz: f32,
    pub delay_ms: u16,
    pub scoop_cents: u16,
    pub scoop_ms: u16,
}

impl Default for PitchMotion {
    fn default() -> Self {
        Self {
            vibrato_cents: 0,
            rate_hz: 5.5,
            delay_ms: 120,
            scoop_cents: 0,
            scoop_ms: 60,
        }
    }
}

impl PitchMotion {
    pub const MAX_VIBRATO: u8 = 100;
    pub const RATE: std::ops::RangeInclusive<f32> = 0.5..=12.;
    pub const MAX_DELAY: u16 = 1500;
    pub const MAX_SCOOP: u16 = 300;
    pub const SCOOP_TIME: std::ops::RangeInclusive<u16> = 10..=500;

    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn validate(self) -> Result<(), String> {
        if self.vibrato_cents > Self::MAX_VIBRATO {
            return Err(format!(
                "Vibrato depth must be 0–{} cents",
                Self::MAX_VIBRATO
            ));
        }
        if !Self::RATE.contains(&self.rate_hz) {
            let (min, max) = Self::RATE.into_inner();
            return Err(format!("Vibrato rate must be {min}–{max} Hz"));
        }
        if self.delay_ms > Self::MAX_DELAY {
            return Err(format!("Vibrato delay must be 0–{} ms", Self::MAX_DELAY));
        }
        if self.scoop_cents > Self::MAX_SCOOP {
            return Err(format!(
                "Pitch scoop depth must be 0–{} cents",
                Self::MAX_SCOOP
            ));
        }
        if !Self::SCOOP_TIME.contains(&self.scoop_ms) {
            let (min, max) = Self::SCOOP_TIME.into_inner();
            return Err(format!("Pitch scoop duration must be {min}–{max} ms"));
        }
        Ok(())
    }

    pub(super) fn ratio(self, time: f64) -> f64 {
        if self.scoop_cents == 0 && self.vibrato_cents == 0 {
            return 1.;
        }
        let ms = time * 1000.;
        let mut cents = 0.;
        if self.scoop_cents > 0 && ms < f64::from(self.scoop_ms) {
            let remaining = 1. - ms / f64::from(self.scoop_ms);
            cents -= f64::from(self.scoop_cents) * remaining * remaining;
        }
        let elapsed = ms - f64::from(self.delay_ms);
        if self.vibrato_cents > 0 && elapsed > 0. {
            // Fade in over half a cycle so short notes start steadily.
            let cycles = elapsed * f64::from(self.rate_hz) / 1000.;
            cents += f64::from(self.vibrato_cents)
                * (2. * cycles).min(1.)
                * (std::f64::consts::TAU * cycles).sin();
        }
        if cents == 0. {
            1.
        } else {
            (cents / 1200.).exp2()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoop_settles_before_delayed_vibrato_swings_both_ways() {
        let motion = PitchMotion {
            scoop_cents: 100,
            scoop_ms: 50,
            vibrato_cents: 20,
            rate_hz: 5.,
            delay_ms: 100,
        };
        let cents = |t| 1200. * motion.ratio(t).log2();
        for (t, expected) in [
            (0., -100.),
            (0.025, -25.),
            (0.05, 0.),
            (0.1, 0.),
            (0.25, -20.),
            (0.35, 20.),
        ] {
            assert!((cents(t) - expected).abs() < 1e-8);
        }
        assert_eq!(PitchMotion::default().ratio(0.456), 1.);
    }

    #[test]
    fn bad_motion_is_rejected() {
        for input in [
            r#"{"scoop_ms":0}"#,
            r#"{"vibrato_cents":101}"#,
            r#"{"rate_hz":0}"#,
            r#"{"delay_ms":1501}"#,
            r#"{"scoop_cents":301}"#,
        ] {
            assert!(
                serde_json::from_str::<PitchMotion>(input)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
    }
}
