//! A figurine keeps its identity and hardware settings across restarts.
use super::{Character, ConnectionState, Device, battery::Battery};
use figurine::status::{FigurineStatus, PlaybackState, ring::BatteryStatus};
use serde_json::{Value, json};
use std::time::Instant;

pub(super) struct Slot {
    pub(super) id: u64,
    pub(super) character: Character,
    pub(super) power: bool,
    pub(super) member: bool,
    pub(super) online: bool,
    pub(super) failed: bool,
    pub(super) battery: Battery,
    pub(super) device: Option<Device>,
    pub(super) stopping: bool,
    pub(super) error: Option<String>,
}

impl Slot {
    pub(super) fn new(id: u64, character: Character, power: bool) -> Self {
        Self {
            id,
            character,
            power,
            member: true,
            online: true,
            failed: false,
            battery: Battery::default(),
            device: None,
            stopping: false,
            error: None,
        }
    }

    pub(super) fn set_charging(&mut self, on: bool) {
        self.battery.set_charging(on);
        self.apply_battery();
    }

    pub(super) fn set_battery(&mut self, percent: u8) {
        self.battery.set_percent(percent);
        self.apply_battery();
    }

    pub(super) fn active_status(&self) -> Option<FigurineStatus> {
        if !self.power || self.stopping || !self.member || !self.online || self.error.is_some() {
            return None;
        }
        self.device.as_ref()?.status()
    }

    pub(super) fn tick_battery(&mut self, now: Instant) {
        let playing = self.battery.drain
            && self.active_status().is_some_and(|s| {
                s.connection == ConnectionState::Connected && s.playback == PlaybackState::Playing
            });
        if self.battery.tick(now, playing) {
            self.apply_battery();
        }
    }

    fn apply_battery(&mut self) {
        if self.battery.percent == 0 {
            self.power = false;
            self.stop();
        }
        if let Some(device) = &self.device {
            device.set_battery(self.battery.status());
        }
    }

    pub(super) fn stop(&mut self) {
        if let Some(device) = &self.device
            && !self.stopping
        {
            self.stopping = true;
            device.request_exit();
        }
    }

    pub(super) fn reap(&mut self) {
        let Some(device) = &mut self.device else {
            return;
        };
        // Read completion before the exit reason so a racing shutdown can't look like an error.
        if device.reconnect_requested() {
            self.member = true;
            self.error = None;
            device.set_offline(!self.online);
        }
        let finished = device.finished();
        if device.power_off_requested() {
            self.power = false;
            self.stopping = true;
        }
        if finished {
            let result = device.finish();
            self.device = None;
            if !self.stopping {
                self.error = Some(result.err().unwrap_or_else(|| "Session ended".into()));
            }
            self.stopping = false;
        }
    }

    pub(super) fn apply(&self) {
        if let Some(device) = &self.device {
            device.set_battery(self.battery.status());
            device.set_audio_failure(self.failed);
            device.set_offline(!self.online || !self.member || self.error.is_some());
        }
    }

    pub(super) fn view(&self, host: bool, seconds: f32) -> Value {
        let mut view = self
            .device
            .as_ref()
            .map(Device::snapshot)
            .unwrap_or_default();
        let battery = self.battery.status();
        if self.device.is_none() && matches!(battery, BatteryStatus::Charging { .. }) {
            battery.indicate(&mut view.pixels, seconds);
        }
        let status = view.status;

        let state = if self.stopping {
            "Stopping"
        } else if !self.power {
            "Off"
        } else if !self.member {
            "Disconnected"
        } else if self.error.is_some() {
            "Error"
        } else if !self.online {
            "Offline"
        } else if self.device.is_none() {
            "Waiting"
        } else {
            match status.map(|s| s.connection) {
                Some(ConnectionState::Connected) => "Connected",
                Some(ConnectionState::Error) => "Audio error",
                _ => "Connecting",
            }
        };
        let assigned = matches!(state, "Connected" | "Audio error");
        json!({
            "id": self.id, "character": self.character.to_string(),
            "power": self.power, "member": self.member, "online": self.online,
            "failed": self.failed, "battery": self.battery.percent,
            "charging": self.battery.charging, "drain": self.battery.drain,
            "lowBattery": matches!(battery, BatteryStatus::Low { .. }),
            "leader":assigned && status.is_some_and(|s|s.leader),
            "host":host,
            "claiming":status.is_some_and(|s|s.claiming),
            "hold": status.map_or(0, |s| s.hold_percent),
            "state": state, "error": self.error, "pixels": view.pixels,
            "tracks": if assigned { view.tracks } else { Vec::new() },
            "playback": status.map(|s| format!("{:?}", s.playback)),
            "beat": status.map(|s| s.beat_position),
            "amplitude": status.map(|s| s.amplitude)
        })
    }
}
