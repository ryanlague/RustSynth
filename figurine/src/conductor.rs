use crate::schedule::Schedule;
use crate::{PreparedPlayer, assignment::Assignment, protocol};
use rust_synth_engine::{config, live_engine::LiveEngine, project::Project};
use std::{
    error::Error,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Peer {
    id: u8,
    stream: TcpStream,
}
impl Peer {
    // A clock probe doubles as a heartbeat while no assignment is in flight.
    fn probe(&mut self) -> io::Result<u64> {
        self.stream.write_all(b"S")?;
        protocol::read_time(&mut self.stream)
    }

    fn clock_offset(&mut self, player: &PreparedPlayer) -> Result<i128> {
        let mut best = (u64::MAX, 0);
        for _ in 0..protocol::CLOCK_PROBES {
            let before = player.now_us();
            let remote = self.probe()?;
            let rtt = player.now_us().saturating_sub(before);
            if rtt < best.0 {
                best = (rtt, i128::from(remote) - i128::from(before + rtt / 2));
            }
        }
        Ok(best.1)
    }
}

pub(crate) struct Conductor {
    mode: Schedule,
    listener: TcpListener,
    peers: Vec<Peer>,
}
impl Conductor {
    pub(crate) fn new(address: SocketAddr, mode: Schedule) -> Result<Self> {
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            mode,
            peers: vec![],
        })
    }

    pub(crate) fn host(&mut self, project: &Project) -> Result<()> {
        let song = serde_json::to_vec(project)?;
        if song.len() as u64 > config::MAX_PROJECT_FILE_BYTES {
            return Err("Song exceeds project size limit".into());
        }
        let player = PreparedPlayer::new(project, None)?;
        let tracks: Vec<_> = project.tracks.iter().map(|t| t.id).collect();
        println!("Listening on {}", self.listener.local_addr()?);
        println!("Player 1 assigned tracks {tracks:?}. Press Enter to play.");
        let (send, input) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let mut line = String::new();
                if !matches!(io::stdin().read_line(&mut line), Ok(n) if n > 0)
                    || send.send(()).is_err()
                {
                    break;
                }
            }
        });
        let mut origin = None;
        let mut staged = None;
        let mut active = Vec::<u8>::new();
        let mut pending: Option<(u64, Vec<u8>)> = None;
        let mut membership_changed = false;
        let mut next_probe = Instant::now();
        let loop_us = (project.settings.length_samples(player.sample_rate) as f64 * 1e6
            / f64::from(player.sample_rate))
        .round() as u64;
        loop {
            match input.try_recv() {
                Ok(()) if origin.is_none() => {
                    let count = self.peers.len();
                    let start = self.schedule(&player, staged.take(), None, loop_us, project)?;
                    player.play_at(start);
                    player.confirm_start()?;
                    membership_changed |= count != self.peers.len();
                    origin = Some(start);
                    if !self.peers.is_empty() {
                        pending = Some((start, self.peers.iter().map(|p| p.id).collect()));
                    }
                    println!("Playing. Press Enter to end the session.");
                }
                Ok(()) | Err(mpsc::TryRecvError::Disconnected) => break,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if Instant::now() >= next_probe {
                let count = self.peers.len();
                self.peers.retain_mut(|peer| match peer.probe() {
                    Ok(_) => true,
                    Err(error) => {
                        eprintln!(
                            "Player {} disconnected: {error}. Leave scheduled ({}).",
                            peer.id,
                            self.mode.label()
                        );
                        false
                    }
                });
                membership_changed |= count != self.peers.len();
                next_probe = Instant::now() + Duration::from_secs(1);
            }
            {
                match self.listener.accept() {
                    Ok((stream, _)) => {
                        stream.set_nonblocking(false)?;
                        stream.set_nodelay(true)?;
                        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
                        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
                        if let Err(error) = self.welcome(
                            stream,
                            &song,
                            &active,
                            pending.as_ref().map_or(&[], |(_, ids)| ids.as_slice()),
                        ) {
                            eprintln!("Join failed: {error}");
                            continue;
                        }
                        membership_changed = true;
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e.into()),
                }
                if let Some((time, ids)) = &pending
                    && player.now_us() >= *time
                    && player.applied(*time)
                {
                    let mut applied = true;
                    self.peers.retain_mut(|peer| {
                        if !ids.contains(&peer.id) {
                            return true;
                        }
                        let mut answer = [0];
                        if let Err(e) = peer
                            .stream
                            .write_all(b"C")
                            .and_then(|_| peer.stream.read_exact(&mut answer))
                        {
                            eprintln!(
                                "Player {} disconnected: {e}. Leave scheduled ({})",
                                peer.id,
                                self.mode.label()
                            );
                            membership_changed = true;
                            return false;
                        }
                        applied &= answer[0] == 1;
                        true
                    });
                    if applied {
                        let present: Vec<_> = ids
                            .iter()
                            .copied()
                            .filter(|id| self.peers.iter().any(|p| p.id == *id))
                            .collect();
                        for id in present.iter().filter(|id| !active.contains(id)) {
                            println!("Player {id} joined playback.");
                        }
                        for id in active.iter().filter(|id| !present.contains(id)) {
                            println!("Player {id} left playback; parts reassigned.");
                        }
                        active = present;
                        pending = None;
                    }
                }
                if membership_changed && pending.is_none() {
                    staged = Some(self.redistribute(project, &tracks, &player)?);
                    membership_changed = false;
                    if origin.is_some() {
                        let count = self.peers.len();
                        let time =
                            self.schedule(&player, staged.take(), origin, loop_us, project)?;
                        pending = Some((time, self.peers.iter().map(|p| p.id).collect()));
                        membership_changed = count != self.peers.len();
                    }
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        for peer in &mut self.peers {
            if let Err(error) = peer.stream.write_all(b"E") {
                eprintln!("Player {} disconnected during shutdown: {error}", peer.id);
            }
        }
        Ok(())
    }

    fn welcome(
        &mut self,
        mut stream: TcpStream,
        song: &[u8],
        active: &[u8],
        pending: &[u8],
    ) -> Result<()> {
        let id = (2..=u8::MAX)
            .find(|id| {
                !active.contains(id)
                    && !pending.contains(id)
                    && self.peers.iter().all(|peer| peer.id != *id)
            })
            .ok_or("Player ID limit reached")?;
        protocol::expect(&mut stream, b"HELLO\n")?;
        stream.write_all(b"WELCOME\n")?;
        stream.write_all(&[id])?;
        println!(
            "Player {id} connected; join scheduled ({}).",
            self.mode.label()
        );
        protocol::send_song(&mut stream, song)?;
        self.peers.push(Peer { id, stream });
        Ok(())
    }

    fn redistribute(
        &mut self,
        project: &Project,
        tracks: &[u8],
        player: &PreparedPlayer,
    ) -> Result<Box<LiveEngine>> {
        loop {
            let ids: Vec<_> = std::iter::once(1)
                .chain(self.peers.iter().map(|p| p.id))
                .collect();
            let parts = Assignment::distribute(tracks, &ids)?;
            let own = player.prepare_part(project, &parts[0].track_ids)?;
            for part in &parts {
                println!(
                    "Player {} assigned tracks {:?}",
                    part.player_id, part.track_ids
                );
            }
            let mut parts = parts[1..].iter();
            let count = self.peers.len();
            self.peers.retain_mut(|peer| {
                let part = parts.next().expect("one assignment per peer");
                let sent = peer
                    .stream
                    .write_all(b"A")
                    .and_then(|_| protocol::send_tracks(&mut peer.stream, &part.track_ids))
                    .and_then(|_| protocol::expect(&mut peer.stream, b"READY\n"));
                if let Err(error) = sent {
                    eprintln!(
                        "Player {} disconnected during assignment: {error}. Leave scheduled ({}).",
                        peer.id,
                        self.mode.label()
                    );
                    return false;
                }
                true
            });
            if count == self.peers.len() {
                return Ok(own);
            }
        }
    }

    fn schedule(
        &mut self,
        player: &PreparedPlayer,
        next: Option<Box<LiveEngine>>,
        origin: Option<u64>,
        loop_us: u64,
        project: &Project,
    ) -> Result<u64> {
        let mut offsets = Vec::new();
        self.peers
            .retain_mut(|peer| match peer.clock_offset(player) {
                Ok(offset) => {
                    offsets.push(offset);
                    true
                }
                Err(error) => {
                    eprintln!(
                        "Player {} disconnected during clock sync: {error}. Leave scheduled ({}).",
                        peer.id,
                        self.mode.label()
                    );
                    false
                }
            });
        let earliest = player.now_us() + 500_000;
        let (time, beat) = origin.map_or((earliest, 0.0), |first| {
            self.mode.handoff(project, first, earliest, loop_us)
        });
        println!(
            "Handoff scheduled ({}) at loop beat {beat:.3} (zero-based), in {} ms.",
            self.mode.label(),
            time.saturating_sub(player.now_us()) / 1000
        );
        let mut offsets = offsets.into_iter();
        self.peers.retain_mut(|peer| {
            let offset = offsets.next().expect("one clock offset per peer");
            let local = (i128::from(time) + offset) as u64;
            if let Err(error) = peer
                .stream
                .write_all(b"P")
                .and_then(|_| peer.stream.write_all(&local.to_be_bytes()))
                .and_then(|_| peer.stream.write_all(&beat.to_bits().to_be_bytes()))
            {
                eprintln!(
                    "Player {} disconnected during scheduling: {error}. Leave scheduled ({}).",
                    peer.id,
                    self.mode.label()
                );
                return false;
            }
            true
        });
        if let Some(mut engine) = next {
            engine.start_at_beat(beat);
            player.switch_at(time, engine)?;
        }
        Ok(time)
    }
}
