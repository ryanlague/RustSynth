//! One-shot song requests share the session listener without joining as a player.
use crate::fetch::file_system::validate_song_id;
use std::{
    error::Error,
    io::{self, Read},
    net::SocketAddr,
};

pub(crate) const GREETING: &[u8; 6] = b"SONG1\n";

pub(crate) fn request(address: SocketAddr, name: &str) -> Result<(), Box<dyn Error>> {
    validate_song_id(name)?;
    super::send_request(address, GREETING, &[&[name.len() as u8], name.as_bytes()])?;
    println!("Conductor accepted song {name}.");
    Ok(())
}

pub(crate) fn read_name(reader: &mut impl Read) -> io::Result<String> {
    let mut length = [0];
    reader.read_exact(&mut length)?;
    let mut name = vec![0; usize::from(length[0])];
    reader.read_exact(&mut name)?;
    String::from_utf8(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}
