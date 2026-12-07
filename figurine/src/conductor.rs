use crate::{PreparedPlayer, assignment::Assignment, protocol, wait_for_enter};
use rust_synth_engine::{config, project::Project};
use std::{
    error::Error,
    io::Write,
    net::{SocketAddr, TcpListener, TcpStream},
};

const PLAYERS: [u8; 3] = [1, 2, 3];
// const PLAYERS: [u8; 1] = [1];

pub(crate) struct Conductor {
    listener: TcpListener,
}

impl Conductor {
    pub(crate) fn new(address: SocketAddr) -> Result<Self, Box<dyn Error>> {
        Ok(Self {
            listener: TcpListener::bind(address)?,
        })
    }

    pub(crate) fn host(&mut self, project: &Project) -> Result<(), Box<dyn Error>> {
        let track_ids: Vec<_> = project.tracks.iter().map(|track| track.id).collect();
        let parts = Assignment::distribute(&track_ids, &PLAYERS)?;
        let song = serde_json::to_vec(project)?;
        if song.len() as u64 > config::MAX_PROJECT_FILE_BYTES {
            return Err("Song exceeds project size limit".into());
        }
        let own = &parts[0];
        let player = PreparedPlayer::new(project, Some(&own.track_ids))?;
        let listener = &self.listener;
        println!("Listening on {}", listener.local_addr()?);
        println!(
            "Player {} ready with tracks {:?}",
            own.player_id, own.track_ids
        );
        let mut peers: Vec<(u8, TcpStream)> = Vec::new();
        for part in &parts[1..] {
            println!("Part 1");
            let (mut stream, _) = listener.accept()?;
            stream.set_nodelay(true)?;
            protocol::expect(&mut stream, b"HELLO\n")?;
            stream.write_all(b"WELCOME\n")?;
            stream.write_all(&[part.player_id])?;
            protocol::send_part(&mut stream, &part.track_ids, &song)?;
            println!(
                "Assigned player {} tracks {:?}",
                part.player_id, part.track_ids
            );
            peers.push((part.player_id, stream));
        }
        for (id, stream) in &mut peers {
            protocol::expect(stream, b"READY\n")
                .map_err(|e| format!("Player {id} did not report ready: {e}"))?;
            println!("Player {id} ready");
        }
        println!("All three players ready. Press Enter to play.");
        wait_for_enter()?;
        let mut offsets = Vec::new();
        for (_, stream) in &mut peers {
            let mut best = (u64::MAX, 0i128);
            for _ in 0..protocol::CLOCK_PROBES {
                let before = player.now_us();
                stream.write_all(b"SYNC\n")?;
                let remote = protocol::read_time(stream)?;
                let after = player.now_us();
                let rtt = after.saturating_sub(before);
                if rtt < best.0 {
                    best = (rtt, i128::from(remote) - i128::from(before + rtt / 2));
                }
            }
            offsets.push(best.1);
        }
        // Allow half a second for delivery and queued device buffers.
        let start = player.now_us() + 500_000;
        for ((_, stream), offset) in peers.iter_mut().zip(offsets) {
            let local_start = u64::try_from(i128::from(start) + offset)?;
            stream.write_all(b"PLAY\n")?;
            stream.write_all(&local_start.to_be_bytes())?;
        }
        player.play_at(start);
        let onset = player.confirm_start()?;
        println!(
            "Player 1 started {} µs after target",
            onset.saturating_sub(start)
        );
        for (id, stream) in &mut peers {
            protocol::expect(stream, b"STARTED\n")?;
            let late = protocol::read_time(stream)?;
            println!("Player {id} started {late} µs after target");
        }
        println!("Playing. Press Enter to end the session.");
        wait_for_enter()?;
        for (_, mut stream) in peers {
            stream.write_all(b"END\n")?;
        }
        Ok(())
    }
}
