//! Device slots survive power cycles. A running slot owns exactly one figurine.
use crate::{device::Device, network::Network};
use controller::Controller;
use engine::{
    character::Character,
    config::MAX_BAND_MEMBERS,
    storage::{characters, songs},
};
use figurine::{input::Edge, status::ConnectionState};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    thread::{self, JoinHandle},
    time::Instant,
};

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
    MasterVolume { percent: u8 },
    VolumeLimit { percent: u8 },
    PlayerVolume { id: u64, percent: u8 },
    Play,
    Pause,
    Stop,
    ResetFaults,
}

mod battery;
pub(crate) mod endurance;
mod slot;
use slot::Slot;

pub struct Band {
    slots: Vec<Slot>,
    retiring: Vec<Device>,
    volume_dir: Option<std::path::PathBuf>,
    next: u64,
    network: Network,
    leader: Option<u64>,
    song: String,
    silent: bool,
    unrestricted: bool,
    started: Instant,
    log: Vec<(u64, String)>,
    command: Option<JoinHandle<Result<()>>>,
    playback: Option<figurine::status::PlaybackState>,
}

impl Band {
    pub fn new(
        song: String,
        character: Character,
        silent: bool,
        network: Network,
        unrestricted: bool,
        volume_dir: Option<std::path::PathBuf>,
    ) -> Result<Self> {
        if !unrestricted {
            characters::validate_ownership()?;
            character.require_song(&song)?;
        }
        songs::get(&song)?;
        let mut band = Self {
            slots: Vec::new(),
            volume_dir,
            retiring: Vec::new(),
            next: 1,
            network,
            leader: None,
            song,
            silent,
            unrestricted,
            started: Instant::now(),
            log: vec![],
            command: None,
            playback: None,
        };
        band.add_bandmate(character, true)?;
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
        self.reap_workers();
        let now = Instant::now();
        for slot in &mut self.slots {
            slot.tick(
                now,
                self.network,
                &self.song,
                self.silent,
                self.unrestricted,
            );
        }
        self.observe_session();
    }

    fn reap_workers(&mut self) {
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
    }

    fn observe_session(&mut self) {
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
        let (playback, song) = self
            .transport_device()
            .map(|(_, device)| device.now_playing())
            .unwrap_or_default();
        if self.playback != playback {
            self.playback = playback;
            if let Some(p) = playback {
                self.record(format!("Playback · {p:?}"));
            }
        }
        if !song.is_empty() && song != self.song {
            self.song = song;
            self.record(format!("Selected {}", self.song));
        }
    }

    // Prefer the host for queued changes. When a Pi hosts, any connected player
    // can report the confirmed song and forward commands through its own controls.
    fn transport_device(&self) -> Option<(&Slot, &Device)> {
        let mut fallback = None;
        for slot in &self.slots {
            let Some(device) = slot.connected_device() else {
                continue;
            };
            if device.is_host() {
                return Some((slot, device));
            }
            fallback.get_or_insert((slot, device));
        }
        fallback
    }

    fn controller(&self) -> Result<Controller> {
        let (_, device) = self.transport_device().ok_or("Waiting for a band")?;
        if self.command.is_some() || device.pending() {
            return Err("A transport change is in progress".into());
        }
        Ok(device.controller.clone())
    }

    pub fn state(&self) -> Value {
        let transport = self.transport_device();
        let transport_id = transport.map(|(slot, _)| slot.id);
        let (queued, pending, owner) = transport
            .map(|(_, device)| device.handoff())
            .unwrap_or_default();
        let volume = transport.map(|(slot, _)| slot.volume.levels().band);
        let seconds = self.started.elapsed().as_secs_f32();
        json!({
            "network": self.network.label(), "transportId": transport_id,
            "masterVolume": volume.map(|v| v.master.percent()),
            "volumeLimit": volume.map(|v| v.limit.percent()),
            "song": &self.song,
            "owner": owner.map(|c| c.to_string()),
            "ownedSongs": owner.map(Character::songs),
            "queued": queued,
            "pending": pending, "busy": self.command.is_some(),
            "silent": self.silent, "limit": MAX_BAND_MEMBERS, "log": self.log,
            "devices": self.slots.iter().map(|s| s.view(seconds)).collect::<Vec<_>>()
        })
    }

    pub fn catalog() -> Result<Value> {
        Ok(json!({
            "characters": characters::names()?,
            "songs": songs::names()?,
            "lowBatteryPercent": figurine::status::ring::LOW_BATTERY_PERCENT,
        }))
    }

    fn command(&mut self, action: Action) -> Result<()> {
        if self.command.is_some() {
            return Err("Another command is in progress".into());
        }
        let controller = match action {
            Action::PlayerVolume { percent, .. }
            | Action::MasterVolume { percent }
            | Action::VolumeLimit { percent } => {
                controller::Level::new(percent).map_err(|e| e.to_string())?;
                // Volume can change while a musical handoff is pending.
                let device = if let Action::PlayerVolume { id, .. } = action {
                    self.slot(id)?.connected_device()
                } else {
                    self.transport_device().map(|(_, device)| device)
                };
                device
                    .ok_or("Waiting for a connected player")?
                    .controller
                    .clone()
            }
            _ => self.controller()?,
        };
        self.command = Some(
            thread::Builder::new()
                .name("transport".into())
                .spawn(move || {
                    match action {
                        Action::MasterVolume { percent } => controller.volume(percent),
                        Action::VolumeLimit { percent } => controller.volume_limit(percent),
                        Action::PlayerVolume { percent, .. } => controller.own_volume(percent),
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
        if self.slots.len() + self.retiring.len() >= MAX_BAND_MEMBERS && !self.retiring.is_empty() {
            return Err("Wait for the previous figurine to leave".into());
        }
        if self.slots.len() >= MAX_BAND_MEMBERS {
            return Err(format!("Maximum {MAX_BAND_MEMBERS} figurines"));
        }

        let id = self.next;
        let mut slot = Slot::new(id, character, power);
        if let Some(dir) = &self.volume_dir {
            let path = dir.join(format!("{id}-{}.json", character.wire_id()));
            slot.volume = figurine::volume::Volume::open(path.clone())
                .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        }
        self.next += 1;
        self.slots.push(slot);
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
