use crate::character::Character;
use crate::{bandmate, conductor::Conductor, schedule::Schedule};
use rust_synth_engine::instrument_set::InstrumentSet;
use rust_synth_engine::instrument_type::Family;
use rust_synth_engine::project::Project;
use std::{
    error::Error,
    net::{SocketAddr, TcpListener, TcpStream},
    thread,
};

pub(crate) const HOST_PLAYER_ID: u8 = 1;

pub(crate) fn host(
    address: SocketAddr,
    schedule: Schedule,
    project: Project,
    instruments: InstrumentSet,
    preference: Option<Family>,
    character: Option<Character>,
) -> Result<(), Box<dyn Error>> {
    let conductor = Conductor::new(address, schedule, project)?;
    // Establish player 1 before accepting bandmates on the public listener.
    let (client, server) = loopback_pair()?;
    let player = thread::Builder::new()
        .name("local-player".into())
        .spawn(move || {
            bandmate::run_local(client, instruments, preference, character)
                .map_err(|error| error.to_string())
        })?;
    let result = conductor.host(server);
    let playback = player.join().map_err(|_| "Local player thread panicked")?;
    playback?;
    result
}

fn loopback_pair() -> std::io::Result<(TcpStream, TcpStream)> {
    let local = TcpListener::bind(("127.0.0.1", 0))?;
    let client = TcpStream::connect(local.local_addr()?)?;
    let (server, _) = local.accept()?;
    Ok((client, server))
}
