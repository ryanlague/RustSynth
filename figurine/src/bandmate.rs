use crate::{PreparedPlayer, protocol};
use std::{
    error::Error,
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
};

pub(crate) fn join(address: SocketAddr) -> Result<(), Box<dyn Error>> {
    let mut stream = TcpStream::connect(address)?;
    stream.set_nodelay(true)?;
    stream.write_all(b"HELLO\n")?;
    protocol::expect(&mut stream, b"WELCOME\n")?;
    let mut id = [0; 1];
    stream.read_exact(&mut id)?;
    let (tracks, project) = protocol::receive_part(&mut stream)?;
    let player = PreparedPlayer::new(&project, Some(&tracks))?;
    stream.write_all(b"READY\n")?;
    println!("Player {} ready with tracks {:?}", id[0], tracks);
    for _ in 0..protocol::CLOCK_PROBES {
        protocol::expect(&mut stream, b"SYNC\n")?;
        stream.write_all(&player.now_us().to_be_bytes())?;
    }
    protocol::expect(&mut stream, b"PLAY\n")?;
    let target = protocol::read_time(&mut stream)?;
    player.play_at(target);
    let onset = player.confirm_start()?;
    stream.write_all(b"STARTED\n")?;
    stream.write_all(&onset.saturating_sub(target).to_be_bytes())?;
    println!("Player {} playing", id[0]);
    protocol::expect(&mut stream, b"END\n")?;
    Ok(())
}
