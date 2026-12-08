use std::{error::Error, io, net::SocketAddr};

pub(crate) const GREETING: &[u8; 6] = b"PLAY1\n";

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Play,
    Pause,
    Stop,
}

impl Action {
    pub(crate) fn read(reader: &mut impl io::Read) -> io::Result<Self> {
        let mut tag = [0];
        reader.read_exact(&mut tag)?;
        match tag[0] {
            b'P' => Ok(Self::Play),
            b'H' => Ok(Self::Pause),
            b'S' => Ok(Self::Stop),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unknown transport command",
            )),
        }
    }

    pub(crate) fn request(self, conductor: SocketAddr) -> Result<(), Box<dyn Error>> {
        let (tag, label) = match self {
            Self::Play => (b'P', "play"),
            Self::Pause => (b'H', "pause"),
            Self::Stop => (b'S', "stop"),
        };
        crate::protocol::send_request(conductor, GREETING, &[&[tag]])?;
        println!("Conductor accepted {label}.");
        Ok(())
    }
}
