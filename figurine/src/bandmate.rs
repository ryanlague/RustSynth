use crate::{
    character::{Character, CharacterName},
    player::PreparedPlayer,
    protocol::{self, Command},
    session::HOST_PLAYER_ID,
};
use rust_synth_engine::instrument_set::InstrumentSet;
use rust_synth_engine::instrument_type::Family;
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

pub(crate) fn join(
    address: SocketAddr,
    instruments: InstrumentSet,
    preference: Option<Family>,
    character: Option<Character>,
) -> Result<(), Box<dyn Error>> {
    let mut stream = TcpStream::connect(address)?;
    let (id, name) = handshake(&mut stream, preference, character, instruments)?;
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
    log::info!("{name} connected.");
    println!("Press Enter to leave.");
    let result = follow(stream, id, name, instruments);
    if leaving.load(Ordering::Acquire) {
        log::info!("{} left the session.", name);
        Ok(())
    } else {
        result
    }
}

pub(crate) fn run_local(
    mut stream: TcpStream,
    instruments: InstrumentSet,
    preference: Option<Family>,
    character: Option<Character>,
) -> Result<(), Box<dyn Error>> {
    let (id, name) = handshake(&mut stream, preference, character, instruments)?;
    follow(stream, id, name, instruments)
}

fn handshake(
    stream: &mut TcpStream,
    preference: Option<Family>,
    character: Option<Character>,
    instruments: InstrumentSet,
) -> io::Result<(u8, CharacterName)> {
    stream.set_nodelay(true)?;
    protocol::send_hello(stream, preference, character, instruments)?;
    protocol::expect(stream, b"WELCOME\n")?;
    let mut welcome = [0; 2];
    stream.read_exact(&mut welcome)?;
    let [id, number] = welcome;
    if id == 0 || number == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid player identity",
        ));
    }
    Ok((
        id,
        CharacterName {
            character: character.unwrap_or_else(|| Character::for_player(id)),
            number,
        },
    ))
}

fn follow(
    mut stream: TcpStream,
    id: u8,
    name: CharacterName,
    instruments: InstrumentSet,
) -> Result<(), Box<dyn Error>> {
    let mut song = protocol::receive_song(&mut stream)?;
    // Only the first player renders the song's metronome.
    let is_host_player = id == HOST_PLAYER_ID;
    song.click_enabled &= is_host_player;
    let player = PreparedPlayer::new(&song, Some(&[]), instruments)?;
    let mut keep_voices = false;
    let mut pending = None;
    let mut scheduled_time = None;
    let mut reported = false;
    loop {
        match Command::read(&mut stream)? {
            Command::ReplaceSong => {
                song = protocol::receive_song(&mut stream)?;
                song.click_enabled &= is_host_player;
                pending = None;
                keep_voices = false;
                stream.write_all(b"READY\n")?;
            }
            Command::AssignTracks(tracks) => {
                pending = Some(player.prepare_part(&song, &tracks)?);
                if !is_host_player {
                    let part = crate::assignment::Assignment {
                        player_id: id,
                        track_ids: tracks,
                    };
                    log::info!(
                        "\n{}",
                        crate::assignment_log::table(&song, &[part], |_| (name, instruments))
                    );
                }
                stream.write_all(b"READY\n")?;
            }
            Command::ReadClock => stream.write_all(&player.now_us().to_be_bytes())?,
            Command::Schedule { time_us, beat } => {
                let mut engine = pending.take().ok_or("Missing assignment")?;
                engine.start_at_beat(beat);
                player.switch_at(time_us, Some(engine), keep_voices)?;
                keep_voices = true;
                if scheduled_time.is_none() {
                    player.play_at(time_us);
                }
                scheduled_time = Some(time_us);
                reported = false;
                if !is_host_player {
                    log::info!("Assignment scheduled at beat {beat:.3} (zero-based)");
                }
            }
            Command::Hold { time_us } => {
                player.switch_at(time_us, None, false)?;
                keep_voices = false;
                scheduled_time = Some(time_us);
                reported = true;
            }
            Command::ConfirmAssignment => {
                let applied = scheduled_time.is_some_and(|time| player.applied(time));
                if applied && !reported && !is_host_player {
                    log::info!(
                        "{} applied its track assignment in the audio callback.",
                        name
                    );
                    reported = true;
                }
                stream.write_all(&[u8::from(applied)])?;
            }
            Command::EndSession => return Ok(()),
        }
    }
}
