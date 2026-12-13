//! Read-only requests for names from the conductor's library.
use std::{
    error::Error,
    io::{self, Read, Write},
    str::FromStr,
};

pub const GREETING: &[u8; 6] = b"LIST1\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Category {
    Songs = b'S',
    Characters = b'C',
    Sounds = b'P',
    DrumKits = b'D',
    Bands = b'B',
    Mixers = b'M',
}

impl Category {
    pub const ALL: [Self; 6] = [
        Self::Songs,
        Self::Characters,
        Self::Sounds,
        Self::DrumKits,
        Self::Bands,
        Self::Mixers,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Songs => "songs",
            Self::Characters => "characters",
            Self::Sounds => "sounds",
            Self::DrumKits => "drum-kits",
            Self::Bands => "bands",
            Self::Mixers => "mixers",
        }
    }

    pub fn read(reader: &mut impl Read) -> io::Result<Self> {
        let mut tag = [0];
        reader.read_exact(&mut tag)?;
        Self::ALL
            .into_iter()
            .find(|&c| c as u8 == tag[0])
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Unknown library category"))
    }

    pub fn request(
        self,
        stream: &mut impl super::Connection,
    ) -> Result<Vec<String>, Box<dyn Error>> {
        super::send_request(stream, GREETING, &[&[self as u8]])?;
        let mut length = [0; 2];
        stream.read_exact(&mut length)?;
        let mut bytes = vec![0; usize::from(u16::from_be_bytes(length))];
        stream.read_exact(&mut bytes)?;
        let text = String::from_utf8(bytes)?;
        if text.is_empty() {
            return Ok(Vec::new());
        }
        text.split('\n')
            .map(|name| {
                if !valid_name(name) {
                    return Err("Invalid library item name".into());
                }
                Ok(name.to_owned())
            })
            .collect()
    }
}

impl FromStr for Category {
    type Err = String;
    fn from_str(name: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|c| c.name() == name)
            .ok_or_else(|| {
                format!(
                    "Unknown category {name:?}. Choose {}",
                    Self::ALL.map(Self::name).join(", ")
                )
            })
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(char::is_control)
}

/// Validate the entire response before acknowledging the request.
pub fn reply(writer: &mut impl Write, result: Result<Vec<String>, String>) -> io::Result<()> {
    let payload = result.and_then(|names| {
        if !names.iter().all(|n| valid_name(n)) {
            return Err("Invalid library item name".into());
        }
        let text = names.join("\n");
        let length =
            u16::try_from(text.len()).map_err(|_| "Library listing exceeds 65535 bytes")?;
        Ok((length, text))
    });
    match payload {
        Ok((length, text)) => {
            super::reply(writer, Ok(()))?;
            writer.write_all(&length.to_be_bytes())?;
            writer.write_all(text.as_bytes())
        }
        Err(error) => super::reply(writer, Err(error.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_length_prefixed_and_errors_replace_the_payload() {
        let mut bytes = Vec::new();
        reply(&mut bytes, Ok(vec![])).unwrap();
        assert_eq!(bytes, [0; 4]);
        bytes.clear();
        reply(&mut bytes, Ok(vec!["A".into(), "é".into()])).unwrap();
        assert_eq!(bytes, b"\0\0\0\x04A\n\xc3\xa9");
        for result in [
            Err("missing".into()),
            Ok(vec!["bad\nname".into()]),
            Ok(vec!["a".repeat(65536)]),
        ] {
            bytes.clear();
            reply(&mut bytes, result).unwrap();
            assert_eq!(
                u16::from_be_bytes([bytes[0], bytes[1]]) as usize,
                bytes.len() - 2
            );
            assert!(bytes.len() > 2);
        }
        assert!(Category::read(&mut &b"?"[..]).is_err());
    }
}
