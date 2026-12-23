//! One-shot session management requests and ordered player departure replies.
use std::{
    error::Error,
    io::{self, Read, Write},
};

pub(crate) const STATUS: &[u8; 6] = b"STAT1\n";
pub(crate) const END: &[u8; 6] = b"ENDS1\n";
pub(crate) const REMOVE: &[u8; 6] = b"DROP1\n";
const ENDED: &[u8; 6] = b"ENDED\n";

pub fn status(stream: &mut impl super::Connection) -> Result<String, Box<dyn Error>> {
    super::send_request(stream, STATUS, &[])?;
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
