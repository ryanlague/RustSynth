//! Drive the simulator directly, without a web server, LAN discovery or saved settings.
mod report;
use super::{Action, Band, ConnectionState, Network};
use engine::config::MAX_BAND_MEMBERS;
use figurine::status::PlaybackState::{self, Held, Playing, Ready};
use report::Report;
use std::{
    thread::sleep,
    time::{Duration, Instant},
};

#[derive(clap::Args)]
pub(crate) struct Options {
    /// Seconds of continuous full-band playback in addition to the scenario.
    #[arg(long, default_value_t = 1800, value_parser=clap::value_parser!(u64).range(1..=86400))]
    seconds: u64,
    /// Keep playing through manual leadership transfers.
    #[arg(long)]
    unrestricted: bool,
}

type Result<T = ()> = controller::Result<T>;
const TIMEOUT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(50);

pub(crate) fn run(options: Options) -> std::result::Result<(), String> {
    let mut report = Report::new(options.seconds, options.unrestricted);
    let result = scenario(&mut report, options).map_err(|e| e.to_string());
    report.finish(result.as_ref().err());
    result
}

fn scenario(report: &mut Report, options: Options) -> Result {
    let band = Band::new(
        "fur_elise".into(),
        "Linnet".parse()?,
        true,
        Network::isolated()?,
        options.unrestricted,
        None,
    )?;
    let mut test = Trial { band, report };
    test.wait("solo discovery", Ready, |b| b.leader == Some(1))?;
    test.band.controller()?.play()?;
    test.wait("solo playback", Playing, |b| has_lead(b, 2))?;

    for n in 2..=MAX_BAND_MEMBERS {
        let name = if n % 2 == 0 { "Thrush" } else { "Linnet" };
        test.band.add_bandmate(name.parse()?, true)?;
        test.wait(&format!("{n} players"), Playing, |_| true)?;
    }
    if !options.unrestricted && !has_lead(&test.band, 2) {
        return Err("Linnet lost the lead after redistribution".into());
    }
    let control = test.band.controller()?;
    control.pause()?;
    test.wait("pause", Held, |_| true)?;
    control.play()?;
    test.wait("resume", Playing, |_| true)?;
    control.tempo(85)?;
    test.wait("tempo", Playing, |_| {
        control.status().is_ok_and(|s| s.contains("Tempo: 85%"))
    })?;
    control.volume(65)?;
    test.wait("volume", Playing, volume_retained)?;
    control.change_song("bwv_847")?;
    test.wait("song change", Playing, |b| b.song == "bwv_847")?;
    test.soak(options.seconds)?;
    test.exercise_faults()?;
    test.transfer_and_recover(options.unrestricted)
}

impl Trial<'_> {
    fn exercise_faults(&mut self) -> Result {
        let id = MAX_BAND_MEMBERS as u64;
        self.band.handle(Action::Audio { id, failed: true })?;
        self.wait("audio fault", Playing, |_| true)?;
        self.band.handle(Action::Audio { id, failed: false })?;
        self.wait("audio restored", Playing, |_| true)?;
        self.band.handle(Action::Membership { id, join: false })?;
        self.wait("leave", Playing, departed)?;
        self.band.handle(Action::Membership { id, join: true })?;
        self.wait("rejoin", Playing, volume_retained)?;
        self.band.handle(Action::Link { id, online: false })?;
        self.wait("lost link", Playing, departed)?;
        self.band.handle(Action::Link { id, online: true })?;
        self.wait("reconnect", Playing, volume_retained)?;

        Ok(())
    }
    fn transfer_and_recover(&mut self, unrestricted: bool) -> Result {
        // Logical leadership can move while the original TCP host remains online.
        let next = self.band.slots[1]
            .connected_device()
            .ok_or("missing successor")?;
        next.controller.claim_leadership()?;
        if unrestricted {
            self.wait("transfer while playing", Playing, |b| {
                b.leader == Some(2) && b.song == "bwv_847"
            })?;
        } else {
            self.wait("new owner's song", Ready, |b| {
                b.leader == Some(2) && b.song == "night_drive" && has_lead(b, 6)
            })?;
            self.band.controller()?.play()?;
            self.wait("restart", Playing, |_| true)?;
        }
        self.band.handle(Action::Power { id: 1, on: false })?;
        self.wait("host loss and election", Ready, |b| {
            b.slots[0].device.is_none() && volume_retained(b)
        })?;
        self.band.handle(Action::Power { id: 1, on: true })?;
        self.wait("host rejoins", Ready, volume_retained)?;
        self.band.controller()?.play()?;
        self.wait("play after recovery", Playing, |_| true)?;
        self.band.controller()?.stop()?;
        self.wait("stop", Ready, |_| true)?;
        self.band.controller()?.end_session()?;
        // Let each worker acknowledge the end before Drop forces open sockets closed.
        let deadline = Instant::now() + TIMEOUT;
        for slot in &mut self.band.slots {
            let mut device = slot.device.take().ok_or("missing player during shutdown")?;
            while !device.finished() {
                if Instant::now() >= deadline {
                    return Err(format!("player {} did not shut down", slot.id).into());
                }
                sleep(POLL);
            }
            device.finish()?;
        }
        self.report.step("session ended", &self.band);
        Ok(())
    }
}

fn departed(b: &Band) -> bool {
    // Wait for the host to retire the old player before reconnecting.
    b.controller().is_ok_and(|control| {
        control.status().is_ok_and(|status| {
            status
                .lines()
                .filter(|line| {
                    line.split_whitespace()
                        .next()
                        .is_some_and(|id| id.parse::<u8>().is_ok())
                })
                .count()
                == b.slots.len() - 1
        })
    }) && b
        .slots
        .last()
        .and_then(|s| s.device.as_ref())
        .is_some_and(|d| !d.linked())
}
fn volume_retained(b: &Band) -> bool {
    b.slots
        .iter()
        .filter(|s| s.power)
        .all(|s| s.volume.levels().band.master.percent() == 65)
}
fn has_lead(b: &Band, track: u8) -> bool {
    b.slots.iter().any(|s| {
        Some(s.id) == b.leader
            && s.connected_device()
                .is_some_and(|d| d.snapshot().tracks.iter().any(|(id, _)| *id == track))
    })
}

struct Trial<'a> {
    band: Band,
    report: &'a mut Report,
}

impl Trial<'_> {
    fn tick(&mut self) -> Result {
        self.band.tick();
        for slot in &self.band.slots {
            if let Some(e) = &slot.error {
                return Err(format!("player {}: {e}", slot.id).into());
            }
        }
        Ok(())
    }

    fn wait(&mut self, label: &str, state: PlaybackState, extra: impl Fn(&Band) -> bool) -> Result {
        let start = Instant::now();
        let mut stable = 0;
        loop {
            self.tick()?;
            if settled(&self.band, state) && extra(&self.band) {
                stable += 1;
                if stable == 4 {
                    self.report.step(label, &self.band);
                    return Ok(());
                }
            } else {
                stable = 0;
            }
            if start.elapsed() >= TIMEOUT {
                return Err(format!("timeout waiting for {label}: {:?}", self.band.log).into());
            }
            sleep(POLL);
        }
    }

    fn soak(&mut self, seconds: u64) -> Result {
        let beats = engine::storage::songs::get(&self.band.song)?.settings.beats;
        let start = Instant::now();
        let mut last = self.report.sample(&self.band, beats)?;
        let mut next = Duration::from_secs(1);
        eprintln!("Running {seconds}s of continuous playback");
        loop {
            sleep(POLL);
            self.tick()?;
            if !settled(&self.band, Playing)
                || !volume_retained(&self.band)
                || self.band.leader != Some(1)
                || self.band.song != "bwv_847"
                || !self.band.slots[0].is_host()
            {
                return Err("unexpected band or playback change during continuous playback".into());
            }
            if start.elapsed() >= next {
                if self
                    .band
                    .slots
                    .iter()
                    .any(|s| s.active_status().is_some_and(|v| v.audio_errors > 0))
                {
                    return Err("unexpected audio stream error".into());
                }
                let sample = self.report.sample(&self.band, beats)?;
                for (slot, (current, previous)) in
                    self.band.slots.iter().zip(sample.iter().zip(&last))
                {
                    if current.0 <= previous.0 || current.1 == previous.1 {
                        return Err(
                            format!("player {} stalled audio or song clock", slot.id).into()
                        );
                    }
                }
                last = sample;
                if start.elapsed().as_secs() >= seconds {
                    break;
                }
                next = Duration::from_secs(start.elapsed().as_secs() + 1);
            }
        }
        self.report.step("continuous playback", &self.band);
        Ok(())
    }
}

fn settled(b: &Band, playback: PlaybackState) -> bool {
    let mut hosts = 0;
    let mut leaders = 0;
    for slot in b.slots.iter().filter(|s| s.power && s.member && s.online) {
        let Some(d) = slot.connected_device() else {
            return false;
        };
        let view = d.snapshot();
        let Some(status) = view.status else {
            return false;
        };
        let expected = if slot.failed {
            ConnectionState::Error
        } else {
            ConnectionState::Connected
        };
        if view.song != b.song
            || view.pending
            || view.tracks.is_empty()
            || status.connection != expected
            || status.playback != playback
        {
            return false;
        }
        hosts += usize::from(d.is_host());
        leaders += usize::from(status.leader);
    }
    hosts == 1 && leaders == 1
}
