// Control messages have fixed lengths. Track IDs and project JSON have length prefixes.
use rust_synth_engine::{config, project::Project};
use std::io::{self, Read, Write};

pub(crate) fn expect(reader: &mut impl Read, expected: &[u8]) -> io::Result<()> {
    let mut received = vec![0; expected.len()];
    reader.read_exact(&mut received)?;
    if received != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Expected {}", String::from_utf8_lossy(expected).trim()),
        ));
    }
    Ok(())
}

pub(crate) fn send_tracks(writer: &mut impl Write, ids: &[u8]) -> io::Result<()> {
    writer.write_all(&(ids.len() as u16).to_be_bytes())?;
    writer.write_all(ids)
}

pub(crate) fn send_song(writer: &mut impl Write, song: &[u8]) -> io::Result<()> {
    writer.write_all(&(song.len() as u32).to_be_bytes())?;
    writer.write_all(song)
}

pub(crate) fn receive_tracks(
    reader: &mut impl Read,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut count = [0; 2];
    reader.read_exact(&mut count)?;
    let count = usize::from(u16::from_be_bytes(count));
    if count > usize::from(u8::MAX) {
        return Err("Too many assigned tracks".into());
    }
    let mut ids = vec![0; count];
    reader.read_exact(&mut ids)?;
    Ok(ids)
}

pub(crate) fn receive_song(reader: &mut impl Read) -> Result<Project, Box<dyn std::error::Error>> {
    let mut size = [0; 4];
    reader.read_exact(&mut size)?;
    let size = u32::from_be_bytes(size);
    if u64::from(size) > config::MAX_PROJECT_FILE_BYTES {
        return Err("Song exceeds project size limit".into());
    }
    let mut bytes = vec![0; size as usize];
    reader.read_exact(&mut bytes)?;
    let project: Project = serde_json::from_slice(&bytes)?;
    project.validate()?;
    Ok(project)
}

// Each probe samples the peer's audio clock. The shortest round trip gives
// the midpoint estimate least affected by network and scheduler delays.
pub(crate) const CLOCK_PROBES: usize = 8;
pub(crate) fn read_time(reader: &mut impl Read) -> io::Result<u64> {
    let mut bytes = [0; 8];
    reader.read_exact(&mut bytes)?;
    Ok(u64::from_be_bytes(bytes))
}
