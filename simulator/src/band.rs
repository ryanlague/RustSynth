//! Device slots survive power cycles. A running slot owns exactly one figurine.
use crate::device::{Airspace, Device};
use controller::Controller;
use engine::{
    character::Character,
    storage::{characters, songs},
};
use figurine::{input::Edge, status::ConnectionState};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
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
    Charging { id: u64, on: bool },
    Drain { id: u64, on: bool },
    Button { id: u64, edge: String },
    Song { name: String },
    Play,
    Pause,
    Stop,
    ConductorColor { rgb: [u8; 3] },
    ResetFaults,
}

mod battery;
mod slot;
use slot::Slot;

pub struct Band {
    slots: Vec<Slot>,
    retiring: Vec<Device>,
    next: u64,
    air: Airspace,
    leader: Option<u64>,
    conductor_color: Arc<Mutex<[u8; 3]>>,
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
            air: Airspace::default(),
            leader: None,
            conductor_color: Arc::new(Mutex::new(figurine::status::ring::CONDUCTOR_COLOR)),
            song,
            silent,
            started: Instant::now(),
            log: vec![],
            command: None,
            playback: None,
        };
        band.record(format!("{character} · Searching for band"));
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
        let now = Instant::now();
        for slot in &mut self.slots {
            slot.tick_battery(now);
            slot.reap();
            if slot.power && slot.device.is_none() {
                let offline = !slot.online || !slot.member || slot.error.is_some();
                match Device::start(
                    slot.id,
                    self.air.clone(),
                    slot.character,
                    self.song.clone(),
                    self.silent,
                    offline,
                    self.conductor_color.clone(),
                ) {
                    Ok(device) => {
                        slot.device = Some(device);
                        slot.apply();
                    }
                    Err(e) => {
                        slot.error = Some(e.to_string());
                        slot.power = false;
                    }
                }
            }
        }
        let leader = self
            .slots
            .iter()
            .find(|slot| slot.active_status().is_some_and(|status| status.leader))
            .map(|s| s.id);
        if self.leader != leader {
            self.leader = leader;
            if let Some(id) = leader {
                self.record(format!("#{id} · Conductor"));
            }
        }
        let snapshot = self.host_snapshot();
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
    }

    fn host_snapshot(&self) -> crate::device::Snapshot {
        self.air
            .current()
            .and_then(|(id, _)| {
                self.slots
                    .iter()
                    .find(|s| s.id == id)?
                    .device
                    .as_ref()
                    .map(Device::snapshot)
            })
            .unwrap_or_default()
    }
    pub fn state(&self) -> Value {
        let host = self.air.current().map(|(id, _)| id);
        let info = self.host_snapshot();
        let seconds = self.started.elapsed().as_secs_f32();
        json!({
            "conductorColor": *self.conductor_color.lock().unwrap(),
            "song": self.song, "queued": info.queued,
            "pending": info.pending || self.command.is_some(),
            "silent": self.silent, "limit": LIMIT, "log": self.log,
            "devices": self.slots.iter().map(|s|s.view(host == Some(s.id), seconds)).collect::<Vec<_>>()
        })
    }

    pub fn catalog(&self) -> Result<Value> {
        Ok(
            json!({"defaultColor":figurine::status::ring::CONDUCTOR_COLOR,"characters":characters::names()?,"songs":songs::names()?}),
        )
    }

    fn command(&mut self, action: Action) -> Result<()> {
        let address = self.air.current().ok_or("Waiting for a band")?.1;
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
        match action {
            Action::Add { character } => self.add_bandmate(character.parse()?, false)?,
            Action::Remove { id } => {
                if self.slots.len() == 1 {
                    return Err("Keep at least one figurine".into());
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
                if on && slot.battery.percent == 0 {
                    return Err("Recharge the battery before powering on".into());
                }
                slot.error = None;
                slot.power = on;
                if on {
                    slot.member = true;
                } else {
                    // Test-only power loss cuts the link without a negotiated leave.
                    if let Some(device) = &slot.device {
                        device.set_offline(true);
                    }
                    slot.stop();
                }
                self.record(format!("#{id} · Power {}", if on { "on" } else { "lost" }));
            }
            Action::Membership { id, join } => {
                let slot = self.slot(id)?;
                slot.member = join;
                slot.error = None;
                slot.apply();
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
                slot.apply();
                self.record(format!(
                    "#{id} · Network {}",
                    if online { "restored" } else { "lost" }
                ));
            }
            Action::Audio { id, failed } => {
                let slot = self.slot(id)?;
                slot.failed = failed;
                slot.apply();
                self.record(format!(
                    "#{id} · Audio {}",
                    if failed { "fault" } else { "restored" }
                ));
            }
            Action::Battery { id, percent } => {
                if percent > 100 {
                    return Err("Battery must be 0–100%".into());
                }
                self.slot(id)?.set_battery(percent);
                self.record(format!("#{id} · Battery {percent}%"));
            }
            Action::Drain { id, on } => {
                self.slot(id)?.battery.drain = on;
                self.record(format!(
                    "#{id} · Playback drain {}",
                    if on { "on" } else { "off" }
                ));
            }
            Action::Charging { id, on } => {
                self.slot(id)?.set_charging(on);
                self.record(format!(
                    "#{id} · Charger {}",
                    if on { "connected" } else { "disconnected" }
                ));
            }
            Action::ConductorColor { rgb } => {
                *self.conductor_color.lock().unwrap() = rgb;
            }
            Action::ResetFaults => {
                for slot in &mut self.slots {
                    slot.online = true;
                    slot.failed = false;
                    slot.error = None;
                    slot.apply();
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
                if slot.stopping {
                    return Ok(());
                }
                if !slot.power && edge == Edge::Down {
                    self.handle(Action::Power { id, on: true })?;
                    self.tick();
                    if let Some(device) = &self.slot(id)?.device {
                        device.edge(Edge::Wake).map_err(|e| e.to_string())?;
                    }
                    return Ok(());
                }
                if let Some(device) = &slot.device {
                    device.edge(edge).map_err(|e| e.to_string())?;
                }
            }
            other => self.command(other)?,
        }
        Ok(())
    }
}

impl Drop for Band {
    fn drop(&mut self) {
        for slot in &mut self.slots {
            slot.stop();
        }
        if let Some(command) = self.command.take() {
            let _ = command.join();
        }
    }
}

#[cfg(test)]
mod tests;
