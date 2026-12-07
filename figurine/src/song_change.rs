//! One-shot song requests share the session listener without joining as a player.
use rust_synth_engine::project::Project;
use std::{
    error::Error,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::Duration,
};

pub(super) const GREETING: &[u8; 6] = b"SONG1\n";

pub(super) fn project_path(name: &str) -> io::Result<String> {
    if name.is_empty()
        || name.len() > 255
        || Path::new(name).file_name() != Some(name.as_ref())
        || name.chars().any(char::is_control)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a project name such as hey_jude",
        ));
    }
    Ok(Project::default_path(name))
}

pub(super) fn request(address: SocketAddr, name: &str) -> Result<(), Box<dyn Error>> {
    project_path(name)?;
    let timeout = Duration::from_secs(15);
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(GREETING)?;
    stream.write_all(&[name.len() as u8])?;
    stream.write_all(name.as_bytes())?;
    let mut length = [0; 2];
    stream.read_exact(&mut length)?;
    let length = u16::from_be_bytes(length);
    if length != 0 {
        let mut message = vec![0; usize::from(length)];
        stream.read_exact(&mut message)?;
        return Err(String::from_utf8(message)?.into());
    }
    println!("Conductor accepted song {name}.");
    Ok(())
}

pub(super) fn read_name(reader: &mut impl Read) -> io::Result<String> {
    let mut length = [0];
    reader.read_exact(&mut length)?;
    let mut name = vec![0; usize::from(length[0])];
    reader.read_exact(&mut name)?;
    String::from_utf8(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub(super) fn reply(writer: &mut impl Write, result: Result<(), Box<dyn Error>>) -> io::Result<()> {
    let message = result.err().map(|e| e.to_string()).unwrap_or_default();
    let length = u16::try_from(message.len()).map_err(io::Error::other)?;
    writer.write_all(&length.to_be_bytes())?;
    writer.write_all(message.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_select_only_named_projects_in_the_conductors_directory() {
        assert_eq!(
            project_path("hey_jude").unwrap(),
            Project::default_path("hey_jude")
        );
        for name in ["", ".", "..", "../hey_jude", "/tmp/song", "two\nlines"] {
            assert!(project_path(name).is_err());
        }
    }
}
