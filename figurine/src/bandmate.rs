use crate::{PreparedPlayer, protocol};
use std::{
    error::Error,
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

pub(crate) fn join(address: SocketAddr) -> Result<(), Box<dyn Error>> {
    let mut stream = TcpStream::connect(address)?;
    stream.set_nodelay(true)?;
    stream.write_all(b"HELLO\n")?;
    protocol::expect(&mut stream, b"WELCOME\n")?;
    let mut id = [0];
    stream.read_exact(&mut id)?;
    let socket = stream.try_clone()?;
    let leaving = Arc::new(AtomicBool::new(false));
    let requested = Arc::clone(&leaving);
    thread::Builder::new()
        .name("bandmate-input".into())
        .spawn(move || {
            if matches!(io::stdin().read_line(&mut String::new()), Ok(n) if n > 0) {
                requested.store(true, Ordering::Release);
                // Wake the network loop even when the conductor is waiting for Play.
                let _ = socket.shutdown(Shutdown::Both);
            }
        })?;
    println!("Player {} connected. Press Enter to leave.", id[0]);
    let result = follow(stream, id[0]);
    if leaving.load(Ordering::Acquire) {
        println!("Player {} left the session.", id[0]);
        Ok(())
    } else {
        result
    }
}

fn follow(mut stream: TcpStream, id: u8) -> Result<(), Box<dyn Error>> {
    let mut song = protocol::receive_song(&mut stream)?;
    song.click_enabled = false;
    let player = PreparedPlayer::new(&song, Some(&[]))?;
    let mut pending = None;
    let mut scheduled = 0;
    let mut reported = false;
    let mut playing = false;
    loop {
        let mut command = [0];
        stream.read_exact(&mut command)?;
        match command[0] {
            b'A' => {
                let tracks = protocol::receive_tracks(&mut stream)?;
                pending = Some(player.prepare_part(&song, &tracks)?);
                println!("Player {} assigned tracks {:?}", id, tracks);
                stream.write_all(b"READY\n")?;
            }
            b'S' => stream.write_all(&player.now_us().to_be_bytes())?,
            b'P' => {
                let time = protocol::read_time(&mut stream)?;
                let beat = f64::from_bits(protocol::read_time(&mut stream)?);
                let mut engine = pending.take().ok_or("Missing assignment")?;
                engine.start_at_beat(beat);
                player.switch_at(time, engine)?;
                scheduled = time;
                reported = false;
                println!("Assignment scheduled at beat {beat:.3} (zero-based)");

                if !playing {
                    player.play_at(time);
                    playing = true;
                }
            }
            b'C' => {
                let applied = player.applied(scheduled);
                if applied && !reported {
                    println!("Player {} playing its assigned tracks.", id);
                    reported = true;
                }
                stream.write_all(&[u8::from(applied)])?;
            }
            b'E' => return Ok(()),
            _ => return Err("Unknown conductor command".into()),
        }
    }
}
