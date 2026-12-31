//! One-shot session management requests and ordered player departure replies.
use std::{
    error::Error,
    io::{self, Read, Write},
};

pub(crate) const VERSION: &[u8; 6] = b"VERS1\n";
pub(crate) const VERSIONS: &[u8; 6] = b"VERA1\n";
pub(crate) const STATUS: &[u8; 6] = b"STAT1\n";
pub(crate) const END: &[u8; 6] = b"ENDS1\n";
pub(crate) const REMOVE: &[u8; 6] = b"DROP1\n";
const ENDED: &[u8; 6] = b"ENDED\n";

pub fn status(stream: &mut impl super::Connection) -> Result<String, Box<dyn Error>> {
    super::send_request(stream, STATUS, &[])?;
    read_response(stream)
}

pub fn version(stream: &mut impl super::Connection, all: bool) -> Result<String, Box<dyn Error>> {
    super::send_request(stream, if all { VERSIONS } else { VERSION }, &[])?;
    read_response(stream)
}

pub fn read_player_report(reader: &mut impl Read) -> io::Result<String> {
    let error = super::read_text(reader)?;
    if !error.is_empty() {
        return Err(io::Error::other("version query declined"));
    }
    let text = super::read_text(reader)?;
    // Reports only contain machine identifiers and timestamps.
    if text.contains('\\') || text.chars().any(char::is_control) {
        return Err(io::Error::other("invalid version metadata"));
    }
    Ok(text)
}

fn read_response(stream: &mut impl Read) -> Result<String, Box<dyn Error>> {
    let text = super::read_text(stream)?;
    if text.chars().any(|c| c.is_control() && c != '\n') {
        return Err("Invalid control character in session status".into());
    }
    Ok(text)
}

pub fn end_session(stream: &mut impl super::Connection) -> Result<(), Box<dyn Error>> {
    super::send_request(stream, END, &[])
}

pub fn remove_player(stream: &mut impl super::Connection, id: u8) -> Result<(), Box<dyn Error>> {
    super::send_request(stream, REMOVE, &[&[id]])
}

pub fn acknowledge_end(writer: &mut impl Write) -> io::Result<()> {
    writer.write_all(ENDED)
}

pub fn expect_end(reader: &mut impl Read) -> io::Result<()> {
    super::expect(reader, ENDED)
}
