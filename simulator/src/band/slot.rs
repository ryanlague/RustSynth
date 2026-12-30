//! A figurine keeps its identity and hardware settings across restarts.
use super::{Character, ConnectionState, Device};
use serde_json::{Value, json};
pub(super) struct Slot {
    pub(super) id: u64,
    pub(super) character: Character,
    pub(super) power: bool,
    pub(super) member: bool,
    pub(super) online: bool,
    pub(super) failed: bool,
    pub(super) battery: u8,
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
            battery: 100,
            device: None,
            stopping: false,
            error: None,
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
    pub(super) fn apply(&self, host_online: bool) {
        if let Some(device) = &self.device {
            device.set_battery(self.battery);
            device.set_audio_failure(self.failed);
            if self.id != 1 {
                device.set_offline(!self.online || !host_online);
            }
        }
    }
    pub(super) fn view(&self, host_online: bool) -> Value {
        let view = self
            .device
            .as_ref()
            .map(Device::snapshot)
            .unwrap_or_default();
        let status = view.status;
        let linked = self.online && (self.id == 1 || host_online);
        let state = if self.stopping {
            "Stopping"
        } else if !self.power {
            "Off"
        } else if !self.member {
            "Disconnected"
        } else if self.error.is_some() {
            "Error"
        } else if !linked && self.id != 1 {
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
            "failed": self.failed, "battery": self.battery,
            "hold": status.map_or(0, |s| s.hold_percent),
            "state": state, "error": self.error, "pixels": view.pixels,
            "tracks": if assigned { view.tracks } else { Vec::new() },
            "playback": status.map(|s| format!("{:?}", s.playback)),
            "beat": status.map(|s| s.beat_position),
            "amplitude": status.map(|s| s.amplitude)
        })
    }
}
