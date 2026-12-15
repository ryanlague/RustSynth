use crate::config;

/// ADDSR continues from the first decay's target to sustain.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SecondDecay {
    pub enabled: bool,
    pub start_level: f64,
    pub duration_sec: f64,
}

impl Default for SecondDecay {
    fn default() -> Self {
        Self {
            enabled: false,
            start_level: 0.85,
            duration_sec: 1.0,
        }
    }
}

impl SecondDecay {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Adsr {
    attack_sec: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    soft_attack_ms: u8,
    decay_sec: f64,
    sustain_level: f64,
    release_sec: f64,
    #[serde(default, skip_serializing_if = "SecondDecay::is_default")]
    second_decay: SecondDecay,
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

impl Adsr {
    pub const MAX_SOFT_ATTACK_MS: u8 = 100;

    pub fn with_soft_attack_ms(mut self, extra: u8) -> Self {
        self.soft_attack_ms = extra;
        self
    }

    pub fn soft_attack_ms(self) -> u8 {
        self.soft_attack_ms
    }

    /// Capture the strike once. Legato changes keep the original attack.
    pub(crate) fn for_velocity(mut self, velocity: crate::looper::Velocity) -> Self {
        let softness = 1. - velocity.gain();
        self.attack_sec += softness * f64::from(self.soft_attack_ms) / 1000.;
        self
    }

    pub fn new(a: f64, d: f64, s: f64, r: f64) -> Self {
        Self {
            attack_sec: a,
            soft_attack_ms: 0,
            decay_sec: d,
            sustain_level: s,
            release_sec: r,
            second_decay: SecondDecay::default(),
        }
    }

    pub fn with_second_decay(mut self, second_decay: SecondDecay) -> Self {
        self.second_decay = second_decay;
        self
    }

    pub fn second_decay(&self) -> SecondDecay {
        self.second_decay
    }

    pub fn validate(&self) -> Result<(), String> {
        for (name, value, max) in [
            ("attack", self.attack_sec, config::MAX_ATTACK_SEC),
            (
                "soft attack (ms)",
                f64::from(self.soft_attack_ms),
                f64::from(Self::MAX_SOFT_ATTACK_MS),
            ),
            ("decay", self.decay_sec, config::MAX_DECAY_SEC),
            ("decay 1 level", self.second_decay.start_level, 1.0),
            (
                "decay 2",
                self.second_decay.duration_sec,
                config::MAX_SECOND_DECAY_SEC,
            ),
            ("sustain", self.sustain_level, 1.0),
            ("release", self.release_sec, config::MAX_RELEASE_SEC),
        ] {
            if !(0.0..=max).contains(&value) {
                return Err(format!(
                    "envelope {name} must be finite and between 0 and {max}"
                ));
            }
        }
        if self.second_decay.enabled && self.second_decay.start_level < self.sustain_level {
            return Err("envelope decay 1 level must be at least sustain".into());
        }
        Ok(())
    }

    pub fn attack_sec(&self) -> f64 {
        self.attack_sec
    }

    pub fn decay_sec(&self) -> f64 {
        self.decay_sec
    }

    pub fn sustain_level(&self) -> f64 {
        self.sustain_level
    }

    pub fn release_sec(&self) -> f64 {
        self.release_sec
    }

    fn held_gain(&self, time: f64) -> f64 {
        if time < self.attack_sec {
            return time / self.attack_sec;
        }

        let second = self.second_decay;
        let first_end = self.attack_sec + self.decay_sec;
        if time < first_end {
            let target = if second.enabled {
                second.start_level
            } else {
                self.sustain_level
            };
            let progress = (time - self.attack_sec) / self.decay_sec;
            return 1.0 + (target - 1.0) * progress;
        }
        if second.enabled && time < first_end + second.duration_sec {
            let progress = (time - first_end) / second.duration_sec;
            return second.start_level + (self.sustain_level - second.start_level) * progress;
        }
        self.sustain_level
    }

    pub fn gain(&self, time: f64, note_off: f64) -> f64 {
        if time < note_off {
            self.held_gain(time)
        } else if self.release_sec > 0.0 && time < note_off + self.release_sec {
            let release_start_gain = self.held_gain(note_off);
            let progress = (time - note_off) / self.release_sec;
            release_start_gain * (1.0 - progress)
        } else {
            0.0
        }
    }
}

impl Default for Adsr {
    fn default() -> Self {
        Self::new(0.01, 0.1, 0.7, 0.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn double_decay() -> Adsr {
        Adsr::new(0.25, 0.5, 0.25, 0.5).with_second_decay(SecondDecay {
            enabled: true,
            start_level: 0.75,
            duration_sec: 4.,
        })
    }

    #[test]
    fn second_decay_reaches_sustain_and_releases_from_either_stage() {
        let env = double_decay();
        env.validate().unwrap();
        for (time, level) in [
            (0., 0.),
            (0.25, 1.),
            (0.5, 0.875),
            (0.75, 0.75),
            (2.75, 0.5),
            (4.75, 0.25),
            (8., 0.25),
        ] {
            assert_eq!(env.gain(time, f64::INFINITY), level);
            assert_eq!(env.gain(time, time), level);
            assert_eq!(env.gain(time + 0.25, time), level / 2.);
            assert_eq!(env.gain(time + 0.5, time), 0.);
        }
    }

    #[test]
    fn zero_length_stages_skip_to_the_next_level() {
        let mut env = double_decay();
        env.attack_sec = 0.;
        env.decay_sec = 0.;
        assert_eq!(env.gain(0., 1.), 0.75);
        env.second_decay.duration_sec = 0.;
        assert_eq!(env.gain(0., 1.), 0.25);
    }

    #[test]
    fn old_envelopes_keep_their_shape_and_bypass_preserves_settings() {
        let json = serde_json::json!({"attack_sec":0.25,"decay_sec":0.5,"sustain_level":0.25,"release_sec":0.5});
        let old: Adsr = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(old).unwrap(), json);
        let mut env = double_decay();
        env.second_decay.enabled = false;
        for i in 0..64 {
            let time = f64::from(i) / 16.;
            assert_eq!(env.gain(time, 3.), old.gain(time, 3.));
        }
        let mut loaded: Adsr = serde_json::from_value(serde_json::to_value(env).unwrap()).unwrap();
        assert_eq!(loaded, env);
        loaded.second_decay.enabled = true;
        assert_eq!(loaded, double_decay());
    }

    #[test]
    fn rejects_invalid_second_decay() {
        for value in [f64::NAN, -1., config::MAX_SECOND_DECAY_SEC + 1.] {
            let mut env = double_decay();
            env.second_decay.duration_sec = value;
            assert!(env.validate().is_err());
        }
        for level in [f64::INFINITY, 1.1, 0.1] {
            let mut env = double_decay();
            env.second_decay.start_level = level;
            assert!(env.validate().is_err());
        }
    }
}
