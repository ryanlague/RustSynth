//! Device slots survive power cycles. A running slot owns exactly one figurine.
use crate::device::Device;
use controller::Controller;
use engine::{
    character::Character,
    storage::{characters, songs},
};
use figurine::{input::Edge, status::ConnectionState};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    thread::{self, JoinHandle},
    time::Instant,
};

const LIMIT: usize = 8;
type Result<T> = std::result::Result<T, String>;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Add { character: String },
    Remove { id: u64 },
    Power { id: u64, on: bool },
    Membership { id: u64, join: bool },
    Link { id: u64, online: bool },
    Audio { id: u64, failed: bool },
    Battery { id: u64, percent: u8 },
    Button { id: u64, edge: String },
    Song { name: String },
    Play,
    Pause,
    Stop,
    ResetFaults,
}

mod slot;
use slot::Slot;

pub struct Band {
    slots: Vec<Slot>,
    retiring: Vec<Device>,
    next: u64,
    address: Option<SocketAddr>,
    song: String,
    silent: bool,
    started: Instant,
    log: Vec<(u64, String)>,
    command: Option<JoinHandle<Result<()>>>,
    playback: Option<figurine::status::PlaybackState>,
}

impl Band {
    pub fn new(song: String, character: Character, silent: bool) -> Result<Self> {
        songs::get(&song)?;
        let mut band = Self {
            slots: vec![Slot::new(1, character, true)],
            retiring: Vec::new(),
            next: 2,
            address: None,
            song,
            silent,
            started: Instant::now(),
            log: vec![],
            command: None,
            playback: None,
        };
        band.record(format!("{character} · Conductor started"));
        band.tick();
        Ok(band)
    }
    fn record(&mut self, message: impl Into<String>) {
        self.log
            .insert(0, (self.started.elapsed().as_secs(), message.into()));
        self.log.truncate(40);
    }
    fn slot(&mut self, id: u64) -> Result<&mut Slot> {
        self.slots
            .iter_mut()
            .find(|slot| slot.id == id)
            .ok_or_else(|| "Unknown figurine".into())
    }
    pub fn tick(&mut self) {
        // A graceful leave can require a handoff. Keep serving the other buttons.
        self.retiring.retain(|device| !device.finished());
        if self.command.as_ref().is_some_and(|c| c.is_finished()) {
            let result = self
                .command
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("Controller thread failed".into()));
            if let Err(e) = result {
                self.record(format!("Command failed · {e}"));
            }
        }
        let host = &mut self.slots[0];
        host.reap();
        if host.device.is_none() {
            self.address = None;
        }
        if host.power && host.device.is_none() && host.error.is_none() {
            match Device::host(host.character, self.song.clone(), self.silent) {
                Ok((addr, dev)) => {
                    self.address = Some(addr);
                    host.device = Some(dev);
                    host.apply(true);
                }
                Err(e) => host.error = Some(e.to_string()),
            }
        }
        let snapshot = host
            .device
            .as_ref()
            .map(Device::snapshot)
            .unwrap_or_default();
        let host_online = host.online;
        let ready = host.power
            && !host.stopping
            && snapshot
                .status
                .is_some_and(|s| s.connection != ConnectionState::Connecting);
        let active = host.power && host.device.is_some() && !host.stopping;
        let playback = snapshot.status.map(|s| s.playback);
        if self.playback != playback {
            self.playback = playback;
            if let Some(p) = playback {
                self.record(format!("Playback · {p:?}"));
            }
        }
        if !snapshot.song.is_empty() && snapshot.song != self.song {
            self.song = snapshot.song;
            self.record(format!("Selected {}", self.song));
        }
        for slot in &mut self.slots[1..] {
            if !active {
                slot.stop();
            }
            slot.reap();
            if ready
                && host_online
                && slot.member
                && slot.online
                && slot.power
                && slot.device.is_none()
                && slot.error.is_none()
            {
                match Device::join(slot.character, self.address.unwrap(), self.silent) {
                    Ok(dev) => {
                        slot.device = Some(dev);
                        slot.apply(host_online);
                    }
                    Err(e) => slot.error = Some(e.to_string()),
                }
            }
        }
    }

    pub fn state(&self) -> Value {
        let host = &self.slots[0];
        let info = host
            .device
            .as_ref()
            .map(Device::snapshot)
            .unwrap_or_default();
        json!({
            "song": self.song, "queued": info.queued,
            "pending": info.pending || self.command.is_some(),
            "silent": self.silent, "limit": LIMIT, "log": self.log,
            "devices": self.slots.iter().map(|s|s.view(host.online)).collect::<Vec<_>>()
        })
    }

    pub fn catalog(&self) -> Result<Value> {
        Ok(json!({"characters":characters::names()?,"songs":songs::names()?}))
    }

    fn command(&mut self, action: Action) -> Result<()> {
        let address = self.address.ok_or("Power on the conductor first")?;
        if self.command.is_some() {
            return Err("A transport command is in progress".into());
        }
        let controller = Controller::new(address);
        self.command = Some(
            thread::Builder::new()
                .name("transport".into())
                .spawn(move || {
                    match action {
                        Action::Song { name } => controller.change_song(&name),
                        Action::Play => controller.play(),
                        Action::Pause => controller.pause(),
                        Action::Stop => controller.stop(),
                        _ => unreachable!(),
                    }
                    .map_err(|e| e.to_string())
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(())
    }
    pub fn add_bandmate(&mut self, character: Character, power: bool) -> Result<()> {
        if self.slots.len() + self.retiring.len() >= LIMIT && !self.retiring.is_empty() {
            return Err("Wait for the previous figurine to leave".into());
        }
        if self.slots.len() >= LIMIT {
            return Err(format!("Maximum {LIMIT} figurines"));
        }

        let id = self.next;
        self.next += 1;
        self.slots.push(Slot::new(id, character, power));
        self.record(format!("Added {character} · #{id}"));
        Ok(())
    }

    pub fn handle(&mut self, action: Action) -> Result<()> {
        let host_online = self.slots[0].online;
        match action {
            Action::Add { character } => self.add_bandmate(character.parse()?, false)?,
            Action::Remove { id } => {
                if id == 1 {
                    return Err("The conductor must stay in the band".into());
                }
                let slot = self.slot(id)?;
                slot.stop();
                if let Some(device) = slot.device.take() {
                    self.retiring.push(device);
                }
                self.slots.retain(|slot| slot.id != id);
                self.record(format!("Removed #{id}"));
            }
            Action::Power { id, on } => {
                let slot = self.slot(id)?;
                if on && slot.battery == 0 {
                    return Err("Recharge the battery before powering on".into());
                }
                slot.error = None;
                slot.power = on;
                if on {
                    slot.member = true;
                } else {
                    // Test-only power loss cuts the link without a negotiated leave.
                    if id == 1 {
                        for player in &self.slots[1..] {
                            if let Some(device) = &player.device {
                                device.set_offline(true);
                            }
                        }
                    } else if let Some(device) = &slot.device {
                        device.set_offline(true);
                    }
                    self.slot(id)?.stop();
                }
                self.record(format!("#{id} · Power {}", if on { "on" } else { "lost" }));
            }
            Action::Membership { id, join } => {
                if id == 1 {
                    return Err("The conductor hosts the band".into());
                }
                let slot = self.slot(id)?;
                slot.member = join;
                slot.error = None;
                if !join {
                    slot.stop();
                }
                self.record(format!(
                    "#{id} · {}",
                    if join { "Joining" } else { "Leaving" }
                ));
            }
            Action::Link { id, online } => {
                let slot = self.slot(id)?;
                slot.online = online;
                if online {
                    slot.error = None;
                }
                let network = self.slots[0].online;
                for slot in &mut self.slots {
                    slot.apply(network);
                }
                self.record(format!(
                    "#{id} · Network {}",
                    if online { "restored" } else { "lost" }
                ));
            }
            Action::Audio { id, failed } => {
                let slot = self.slot(id)?;
                slot.failed = failed;
                slot.apply(host_online);
                self.record(format!(
                    "#{id} · Audio {}",
                    if failed { "fault" } else { "restored" }
                ));
            }
            Action::Battery { id, percent } => {
                if percent > 100 {
                    return Err("Battery must be 0–100%".into());
                }
                let slot = self.slot(id)?;
                slot.battery = percent;
                if percent == 0 {
                    slot.power = false;
                    slot.stop();
                }
                slot.apply(host_online);
                self.record(format!("#{id} · Battery {percent}%"));
            }
            Action::ResetFaults => {
                for slot in &mut self.slots {
                    slot.online = true;
                    slot.failed = false;
                    slot.battery = 100;
                    slot.error = None;
                    slot.apply(true);
                }
                self.record("Cleared faults");
            }
            Action::Button { id, edge } => {
                let slot = self.slot(id)?;
                let edge = match edge.as_str() {
                    "down" => Edge::Down,
                    "up" => Edge::Up,
                    "cancel" => Edge::Cancel,
                    _ => return Err("Invalid button edge".into()),
                };
                // The wake press belongs to the power switch. Never forward it to playback.
                if edge == Edge::Down && !slot.stopping {
                    if !slot.power {
                        return self.handle(Action::Power { id, on: true });
                    }
                    if !slot.member {
                        return self.handle(Action::Membership { id, join: true });
                    }
                }
                if slot.stopping && edge != Edge::Down {
                    return Ok(());
                }
                let Some(device) = &slot.device else {
                    // Release or cancellation may arrive before the player starts.
                    return if edge == Edge::Down {
                        Err("Device is unavailable".into())
                    } else {
                        Ok(())
                    };
                };
                if edge == Edge::Down
                    && (slot.stopping
                        || !device
                            .snapshot()
                            .status
                            .is_some_and(|s| s.connection != ConnectionState::Connecting))
                {
                    return Err("Device is unavailable".into());
                }
                device.edge(edge).map_err(|e| e.to_string())?;
            }
            other => self.command(other)?,
        }
        Ok(())
    }
}

impl Drop for Band {
    fn drop(&mut self) {
        // Let the conductor send EndSession while the other players can still acknowledge it.
        if let Some(host) = &mut self.slots[0].device {
            host.request_exit();
            if let Err(e) = host.finish() {
                eprintln!("Session shutdown: {e}");
            }
        }
        if let Some(command) = self.command.take() {
            let _ = command.join();
        }
    }
}

#[cfg(test)]
mod tests;
