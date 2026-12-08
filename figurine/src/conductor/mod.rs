mod peer;
mod schedule;

pub(crate) use schedule::Schedule;

use self::peer::Peer;
use crate::{
    assignment::{Assignment, Track},
    character::CharacterName,
    protocol::{
        self, song_change,
        transport::{self, Action},
    },
    session::HOST_PLAYER_ID,
};
use rust_synth_engine::{config, song::Song};
use std::{
    error::Error,
    io::{self, Read},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const HANDOFF_TIMEOUT_US: u64 = 5_000_000;
const SCHEDULE_LEAD_US: u64 = 500_000;

#[derive(Clone, Copy)]
enum Playback {
    Held {
        offset_us: u64,
    },
    Running {
        start_us: u64,
        last_reported_cycle: u64,
    },
}

impl Playback {
    fn start_us(self) -> Option<u64> {
        match self {
            Self::Held { .. } => None,
            Self::Running { start_us, .. } => Some(start_us),
        }
    }
}

struct Handoff {
    song_name: Option<String>,
    transport_notice: Option<String>,
    time_us: u64,
    peer_ids: Vec<u8>,
}

struct SessionSong {
    score: Song,
    bytes: Vec<u8>,
    tracks: Vec<Track>,
    loop_length_us: u64,
}

impl SessionSong {
    fn new(song: Song) -> Result<Self> {
        let song_bytes = serde_json::to_vec(&song)?;
        if song_bytes.len() as u64 > config::MAX_PROJECT_FILE_BYTES {
            return Err("Song exceeds the size limit".into());
        }
        let loop_length_us = song.settings.length_samples(1_000_000) as u64;
        let tracks = song
            .tracks
            .iter()
            .map(|track| {
                let slot = song
                    .instruments
                    .iter()
                    .find(|slot| slot.id == track.instrument_id)
                    .ok_or("Track references an unknown instrument")?;
                Ok(Track {
                    id: track.id,
                    kind: slot.instrument_type(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if tracks.is_empty() {
            return Err("A session needs at least one track".into());
        }
        Ok(Self {
            score: song,
            bytes: song_bytes,
            tracks,
            loop_length_us,
        })
    }
}

pub(crate) struct Conductor {
    listener: TcpListener,
    peers: Vec<Peer>,
    song: SessionSong,
    next_song: Option<(String, SessionSong)>,
    epoch: Instant,
    schedule: Schedule,
    playback: Playback,
    // A connected peer becomes active only after audio confirms the handoff.
    active_ids: Vec<u8>,
    names: std::collections::BTreeMap<u8, CharacterName>,
    scheduled_handoff: Option<Handoff>,
    needs_assignment: bool,
    next_heartbeat: Instant,
}

impl Conductor {
    pub(crate) fn new(address: SocketAddr, schedule: Schedule, song: Song) -> Result<Self> {
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            schedule,
            song: SessionSong::new(song)?,
            next_song: None,
            epoch: Instant::now(),
            peers: Vec::new(),
            active_ids: Vec::new(),
            names: Default::default(),
            next_heartbeat: Instant::now(),
            scheduled_handoff: None,
            playback: Playback::Held { offset_us: 0 },
            needs_assignment: false,
        })
    }

    pub(crate) fn host(mut self, local_player: TcpStream) -> Result<()> {
        self.accept_connection(local_player)?;
        self.update_assignments()?;
        log::info!("Listening on {}", self.listener.local_addr()?);
        println!("Press Enter to play.");
        let input = enter_key_events();
        loop {
            match input.try_recv() {
                Ok(()) if self.playback.start_us().is_none() => {
                    if let Err(error) = self.transport(Action::Play) {
                        log::warn!("{error}");
                    }
                }
                Ok(()) | Err(TryRecvError::Disconnected) => break,
                Err(TryRecvError::Empty) => {}
            }
            self.check_connections()?;
            self.accept_bandmate()?;
            if !self.peers.iter().any(|peer| peer.id == HOST_PLAYER_ID) {
                return Err("The local player disconnected".into());
            }
            self.confirm_handoff()?;
            self.report_loop_restart();
            self.apply_song_change()?;
            self.update_assignments()?;
            thread::sleep(Duration::from_millis(10));
        }
        for peer in &mut self.peers {
            if let Err(error) = peer.end_session() {
                log::warn!("{} disconnected during shutdown: {error}", peer.name);
            }
        }
        Ok(())
    }

    fn transport(&mut self, action: Action) -> Result<()> {
        if self.scheduled_handoff.is_some() || self.next_song.is_some() {
            return Err("A playback handoff is pending. Try again after it completes.".into());
        }
        match (action, self.playback) {
            (Action::Play, Playback::Running { .. }) => Err("Playback is already running".into()),
            (Action::Pause, Playback::Held { .. }) => {
                Err("Playback is already paused or stopped".into())
            }
            (Action::Stop, Playback::Held { .. }) => {
                self.playback = Playback::Held { offset_us: 0 };
                log::info!("Playback stopped at beat 0.");
                Ok(())
            }
            (Action::Play, Playback::Held { offset_us }) => {
                self.needs_assignment = true;
                self.prepare_until_ready()?;
                let beat = self.beat_at_offset(offset_us);
                let start = self.schedule_playback(None, Some(beat))?;
                self.playback = Playback::Running {
                    start_us: start - offset_us,
                    last_reported_cycle: 0,
                };
                log::info!("Play scheduled at beat {beat:.3}.");
                println!("Press Enter to end the session.");
                Ok(())
            }
            (Action::Pause | Action::Stop, Playback::Running { start_us, .. }) => {
                let epoch = self.epoch;
                self.contact_peers("clock sync", |peer| peer.sync_clock(epoch))?;
                let time = self.epoch.elapsed().as_micros() as u64 + SCHEDULE_LEAD_US;
                let peer_ids: Vec<_> = self
                    .peers
                    .iter()
                    .filter(|peer| self.active_ids.contains(&peer.id))
                    .map(|peer| peer.id)
                    .collect();
                self.contact_peers("transport", |peer| {
                    if peer_ids.contains(&peer.id) {
                        peer.schedule(time, None)?;
                    }
                    Ok(())
                })?;
                let notice = if matches!(action, Action::Pause) {
                    let offset_us = (time - start_us) % self.song.loop_length_us;
                    self.playback = Playback::Held { offset_us };
                    let beat = self.beat_at_offset(offset_us);
                    log::info!("Pause scheduled at beat {beat:.3}.");
                    format!("Playback paused at beat {beat:.3}.")
                } else {
                    self.playback = Playback::Held { offset_us: 0 };
                    log::info!("Stop scheduled.");
                    "Playback stopped at beat 0.".into()
                };
                self.scheduled_handoff = Some(Handoff {
                    song_name: None,
                    transport_notice: Some(notice),
                    time_us: time,
                    peer_ids,
                });
                Ok(())
            }
        }
    }

    fn beat_at_offset(&self, offset_us: u64) -> f64 {
        offset_us as f64 / self.song.loop_length_us as f64
            * f64::from(self.song.score.settings.beats)
    }

    fn check_connections(&mut self) -> Result<()> {
        if Instant::now() >= self.next_heartbeat {
            self.contact_peers("heartbeat", |peer| peer.read_clock().map(|_| ()))?;
            self.next_heartbeat = Instant::now() + Duration::from_secs(1);
        }
        Ok(())
    }

    fn accept_bandmate(&mut self) -> Result<()> {
        match self.listener.accept() {
            Ok((stream, _)) => {
                if let Err(error) = self.accept_connection(stream) {
                    log::warn!("Connection failed: {error}");
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    fn accept_connection(&mut self, mut stream: TcpStream) -> Result<()> {
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let timeout = Some(Duration::from_secs(10));
        stream.set_read_timeout(timeout)?;
        stream.set_write_timeout(timeout)?;
        let mut greeting = [0; 6];
        stream.read_exact(&mut greeting)?;
        match &greeting {
            protocol::HELLO => self.welcome_bandmate(stream),
            song_change::GREETING => {
                let name = song_change::read_name(&mut stream)?;
                let result = self.queue_song(&name);
                protocol::reply(&mut stream, result)?;
                Ok(())
            }
            transport::GREETING => {
                let action = Action::read(&mut stream)?;
                let result = self.transport(action);
                protocol::reply(&mut stream, result)?;
                Ok(())
            }
            _ => Err("Unknown session greeting or incompatible figurine version".into()),
        }
    }

    fn queue_song(&mut self, name: &str) -> Result<()> {
        if self.next_song.is_some() {
            return Err("A song change is already queued".into());
        }
        let path = song_change::named_song_path(name)?;
        let song = Song::read(&path).map_err(|e| format!("Could not load {name}: {e}"))?;
        self.next_song = Some((name.to_owned(), SessionSong::new(song)?));
        log::info!("Song change queued: {name}.");
        Ok(())
    }

    fn apply_song_change(&mut self) -> Result<()> {
        if self.scheduled_handoff.is_some() {
            return Ok(());
        }
        let Some((name, next)) = self.next_song.take() else {
            return Ok(());
        };
        self.contact_peers("song change", |peer| peer.replace_song(&next.bytes))?;
        let previous = std::mem::replace(&mut self.song, next);
        self.needs_assignment = true;
        self.prepare_until_ready()?;
        if self.playback.start_us().is_some() {
            let start = self.schedule_playback(Some((name, &previous)), None)?;
            self.playback = Playback::Running {
                start_us: start,
                last_reported_cycle: 0,
            };
        } else {
            self.playback = Playback::Held { offset_us: 0 };
            log::info!("Song selected: {name}.");
        }
        Ok(())
    }

    fn welcome_bandmate(&mut self, stream: TcpStream) -> Result<()> {
        let id = (HOST_PLAYER_ID..=u8::MAX)
            .find(|id| !self.id_in_use(*id))
            .ok_or("Player ID limit reached")?;
        let used_names = self
            .names
            .iter()
            .filter(|(id, _)| self.id_in_use(**id))
            .map(|(_, name)| *name);
        let mut peer = Peer::welcome(stream, id, used_names)?;
        self.names.insert(id, peer.name);
        log::info!(
            "{} connected; join scheduled ({}).",
            peer.name,
            self.schedule.label()
        );
        peer.send_song(&self.song.bytes)?;
        self.peers.push(peer);
        self.needs_assignment = true;
        Ok(())
    }

    fn id_in_use(&self, id: u8) -> bool {
        self.peers.iter().any(|peer| peer.id == id)
            || self.active_ids.contains(&id)
            || self
                .scheduled_handoff
                .as_ref()
                .is_some_and(|handoff| handoff.peer_ids.contains(&id))
    }

    // Membership can change during any request. Keep the survivors and arrange
    // another distribution once the current handoff has finished.
    fn contact_peers(
        &mut self,
        operation: &str,
        mut request: impl FnMut(&mut Peer) -> io::Result<()>,
    ) -> Result<()> {
        let mut local_error = None;
        let previous_count = self.peers.len();
        self.peers.retain_mut(|peer| match request(peer) {
            Ok(()) => true,
            Err(error) if peer.id == HOST_PLAYER_ID => {
                local_error = Some(format!("Local player failed during {operation}: {error}"));
                false
            }
            Err(error) => {
                log::warn!(
                    "{} disconnected during {operation}: {error}. Leave scheduled ({}).",
                    peer.name,
                    self.schedule.label()
                );
                false
            }
        });
        self.needs_assignment |= self.peers.len() != previous_count;
        match local_error {
            Some(error) => Err(error.into()),
            None => Ok(()),
        }
    }

    fn update_assignments(&mut self) -> Result<()> {
        if self.scheduled_handoff.is_some() || !self.needs_assignment {
            return Ok(());
        }
        self.prepare_until_ready()?;
        if self.playback.start_us().is_some() {
            self.schedule_playback(None, None)?;
        }
        Ok(())
    }

    fn prepare_until_ready(&mut self) -> Result<()> {
        while self.needs_assignment {
            self.needs_assignment = false;
            self.prepare_assignments()?;
        }
        Ok(())
    }

    fn prepare_assignments(&mut self) -> Result<()> {
        let requests: Vec<_> = self
            .peers
            .iter()
            .map(|peer| (peer.id, peer.preference))
            .collect();
        let parts = Assignment::distribute(&self.song.tracks, &requests)?;
        log::info!("Preparing track assignments.");
        log::info!(
            "\n{}",
            crate::assignment_log::table(&self.song.score, &parts, |id| {
                let peer = self
                    .peers
                    .iter()
                    .find(|peer| peer.id == id)
                    .expect("assigned player is connected");
                (peer.name, peer.instruments)
            })
        );
        let mut assignments = parts.into_iter();
        self.contact_peers("assignment", |peer| {
            let part = assignments
                .next()
                .expect("one assignment per connected peer");
            debug_assert_eq!(part.player_id, peer.id);
            peer.assign_tracks(part.track_ids)
        })
    }

    fn schedule_playback(
        &mut self,
        song_change: Option<(String, &SessionSong)>,
        start_beat: Option<f64>,
    ) -> Result<u64> {
        let epoch = self.epoch;
        self.contact_peers("clock sync", |peer| peer.sync_clock(epoch))?;
        let earliest = (self.epoch.elapsed().as_micros() as u64) + SCHEDULE_LEAD_US;
        let (schedule, timing_song, song_name) = match song_change {
            Some((name, outgoing)) => (Schedule::LoopBoundary, outgoing, Some(name)),
            None => (self.schedule, &self.song, None),
        };
        let (time, beat) = match self.playback.start_us() {
            Some(start) => schedule.handoff(
                &timing_song.score,
                start,
                earliest,
                timing_song.loop_length_us,
            ),
            None => (earliest, start_beat.unwrap_or_default()),
        };
        log::info!(
            "Handoff scheduled ({}) at loop beat {beat:.3} (zero-based), in {} ms.",
            schedule.label(),
            time.saturating_sub(self.epoch.elapsed().as_micros() as u64) / 1000
        );
        self.contact_peers("scheduling", |peer| peer.schedule(time, Some(beat)))?;
        self.scheduled_handoff = Some(Handoff {
            song_name,
            transport_notice: start_beat.map(|beat| format!("Playback started at beat {beat:.3}.")),
            time_us: time,
            peer_ids: self.peers.iter().map(|p| p.id).collect(),
        });
        Ok(time)
    }

    fn confirm_handoff(&mut self) -> Result<()> {
        let now = self.epoch.elapsed().as_micros() as u64;
        let Some(handoff) = self
            .scheduled_handoff
            .take_if(|handoff| now >= handoff.time_us)
        else {
            return Ok(());
        };
        let mut all_applied = true;
        self.contact_peers("handoff confirmation", |peer| {
            if handoff.peer_ids.contains(&peer.id) {
                let applied = peer.applied_assignment()?;
                if !applied && now - handoff.time_us > HANDOFF_TIMEOUT_US {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "Audio callback missed handoff",
                    ));
                }
                all_applied &= applied;
            }
            Ok(())
        })?;
        if all_applied {
            let present = self
                .peers
                .iter()
                .map(|peer| peer.id)
                .filter(|id| handoff.peer_ids.contains(id))
                .collect();
            self.report_membership(present);
            if let Some(notice) = handoff.transport_notice {
                log::info!("{notice}");
            }
            if let Some(name) = handoff.song_name {
                log::info!("Song changed: {name}.");
            }
        } else {
            self.scheduled_handoff = Some(handoff);
        }
        Ok(())
    }

    fn report_loop_restart(&mut self) {
        let Playback::Running {
            start_us,
            last_reported_cycle,
        } = &mut self.playback
        else {
            return;
        };
        let now = self.epoch.elapsed().as_micros() as u64;
        let cycle = now.saturating_sub(*start_us) / self.song.loop_length_us;
        if cycle > *last_reported_cycle {
            *last_reported_cycle = cycle;
            log::debug!("Loop restarted at beat 0 (pass {}).", cycle + 1);
        }
    }

    fn report_membership(&mut self, present: Vec<u8>) {
        for id in present.iter().filter(|id| !self.active_ids.contains(id)) {
            log::info!("{} joined playback.", self.names[id]);
        }
        for id in self.active_ids.iter().filter(|id| !present.contains(id)) {
            log::info!("{} left playback; parts reassigned.", self.names[id]);
        }
        self.active_ids = present;
    }
}

fn enter_key_events() -> Receiver<()> {
    let (sender, input) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        loop {
            line.clear();
            if !matches!(io::stdin().read_line(&mut line), Ok(n) if n > 0)
                || sender.send(()).is_err()
            {
                break;
            }
        }
    });
    input
}
