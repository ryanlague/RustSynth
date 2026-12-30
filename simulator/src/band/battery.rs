//! Accelerated battery model. One second of charging or playback equals one percent.
use figurine::status::ring::BatteryStatus;
use std::time::{Duration, Instant};

pub(super) struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub drain: bool,
    last_update: Instant,
    remainder: Duration,
}

impl Default for Battery {
    fn default() -> Self {
        Self {
            percent: 100,
            charging: false,
            drain: false,
            last_update: Instant::now(),
            remainder: Duration::ZERO,
        }
    }
}

impl Battery {
    pub fn status(&self) -> BatteryStatus {
        match (self.charging, self.percent) {
            (true, percent) => BatteryStatus::Charging { percent },
            (false, 0..=15) => BatteryStatus::Low,
            _ => BatteryStatus::Normal,
        }
    }

    pub fn set_charging(&mut self, on: bool) {
        if self.charging != on {
            self.charging = on;
            self.reset_interval();
        }
    }

    pub fn set_percent(&mut self, percent: u8) {
        self.percent = percent;
        self.reset_interval();
    }

    fn reset_interval(&mut self) {
        self.last_update = Instant::now();
        self.remainder = Duration::ZERO;
    }

    /// Returns true when the displayed level changes.
    pub fn tick(&mut self, now: Instant, playing: bool) -> bool {
        let elapsed = now.duration_since(self.last_update);
        self.last_update = now;
        // Idle or balanced. Keep partial seconds across pauses.
        let consuming = self.drain && playing;
        if self.charging == consuming {
            return false;
        }
        let total = self.remainder + elapsed;
        self.remainder = Duration::from_nanos(u64::from(total.subsec_nanos()));
        let points = total.as_secs().min(100) as u8;
        let previous = self.percent;
        self.percent = if self.charging {
            (previous + points).min(100)
        } else {
            previous.saturating_sub(points)
        };
        self.percent != previous
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_active_playback_counts_toward_drain() {
        let mut battery = Battery::default();
        let start = battery.last_update;
        assert!(!battery.tick(start + Duration::from_secs(5), true));
        battery.drain = true;
        let mut tick = |ms, playing| {
            battery.tick(start + Duration::from_millis(ms), playing);
            battery.percent
        };
        assert_eq!(tick(5600, true), 100);
        assert_eq!(tick(10600, false), 100);
        assert_eq!(tick(11000, true), 99);
        assert_eq!(tick(14000, true), 96);
        assert_eq!(tick(200000, true), 0);
    }

    #[test]
    fn charger_balances_playback_and_charges_during_pauses() {
        let mut battery = Battery::default();
        battery.set_percent(60);
        battery.drain = true;
        battery.set_charging(true);
        let start = battery.last_update;
        assert!(!battery.tick(start + Duration::from_secs(10), true));
        assert_eq!(battery.percent, 60);
        assert!(battery.tick(start + Duration::from_secs(14), false));
        assert_eq!(battery.percent, 64);
    }
}
