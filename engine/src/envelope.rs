use crate::config;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Adsr {
    attack_sec: f64,
    decay_sec: f64,
    sustain_level: f64,
    release_sec: f64,
}

impl Adsr {
    pub fn new(a: f64, d: f64, s: f64, r: f64) -> Self {
        Self {
            attack_sec: a,
            decay_sec: d,
            sustain_level: s,
            release_sec: r,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        for (name, value, max) in [
            ("attack", self.attack_sec, config::MAX_ATTACK_SEC),
            ("decay", self.decay_sec, config::MAX_DECAY_SEC),
            ("sustain", self.sustain_level, 1.0),
            ("release", self.release_sec, config::MAX_RELEASE_SEC),
        ] {
            if !(0.0..=max).contains(&value) {
                return Err(format!(
                    "envelope {name} must be finite and between 0 and {max}"
                ));
            }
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
            time / self.attack_sec
        } else if time < self.attack_sec + self.decay_sec {
            let progress = (time - self.attack_sec) / self.decay_sec;
            1.0 + (self.sustain_level - 1.0) * progress
        } else {
            self.sustain_level
        }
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
