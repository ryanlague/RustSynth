//! The conductor's connection to one bandmate.
use crate::character::{Character, CharacterName};
use crate::protocol::{self, Command};
use rust_synth_engine::{instrument_set::InstrumentSet, instrument_type::Family};
use std::{
    io::{self, Read, Write},
    net::TcpStream,
    time::Instant,
};

const CLOCK_PROBES: usize = 8;

pub(super) struct Peer {
    pub id: u8,
    pub name: CharacterName,
    pub instruments: InstrumentSet,
    pub preference: Option<Family>,
    stream: TcpStream,
    clock_offset_us: i128,
}

impl Peer {
    pub fn welcome(
        mut stream: TcpStream,
        id: u8,
        used_names: impl Iterator<Item = CharacterName>,
    ) -> io::Result<Self> {
        let (preference, character, instruments) = protocol::receive_hello(&mut stream)?;
        let name = CharacterName::available(
            character.unwrap_or_else(|| Character::for_player(id)),
            used_names,
        );
        stream.write_all(b"WELCOME\n")?;
        stream.write_all(&[id, name.number])?;
        Ok(Self {
            id,
            preference,
            instruments,
            name,
            stream,
            clock_offset_us: 0,
        })
    }

    pub fn send_song(&mut self, song: &[u8]) -> io::Result<()> {
        protocol::send_song(&mut self.stream, song)
    }

    pub fn replace_song(&mut self, song: &[u8]) -> io::Result<()> {
        Command::ReplaceSong.write(&mut self.stream)?;
        self.send_song(song)?;
        protocol::expect(&mut self.stream, b"READY\n")
    }

    pub fn assign_tracks(&mut self, tracks: Vec<u8>) -> io::Result<()> {
        Command::AssignTracks(tracks).write(&mut self.stream)?;
        protocol::expect(&mut self.stream, b"READY\n")
    }

    pub fn read_clock(&mut self) -> io::Result<u64> {
        Command::ReadClock.write(&mut self.stream)?;
        protocol::read_time(&mut self.stream)
    }

    pub fn sync_clock(&mut self, epoch: Instant) -> io::Result<()> {
        let mut shortest_round_trip = u64::MAX;
        // The shortest round trip gives the least delayed midpoint estimate.
        for _ in 0..CLOCK_PROBES {
            let before = epoch.elapsed().as_micros() as u64;
            let remote = self.read_clock()?;
            let round_trip = epoch.elapsed().as_micros() as u64 - before;
            if round_trip < shortest_round_trip {
                shortest_round_trip = round_trip;
                self.clock_offset_us = i128::from(remote) - i128::from(before + round_trip / 2);
            }
        }
        Ok(())
    }

    pub fn schedule(&mut self, conductor_time: u64, beat: Option<f64>) -> io::Result<()> {
        let local_time = u64::try_from(i128::from(conductor_time) + self.clock_offset_us)
            .map_err(|_| io::Error::other("Scheduled time outside peer clock range"))?;
        let command = match beat {
            Some(beat) => Command::Schedule {
                time_us: local_time,
                beat,
            },
            None => Command::Hold {
                time_us: local_time,
            },
        };
        command.write(&mut self.stream)
    }

    pub fn applied_assignment(&mut self) -> io::Result<bool> {
        Command::ConfirmAssignment.write(&mut self.stream)?;
        let mut answer = [0];
        self.stream.read_exact(&mut answer)?;
        Ok(answer[0] == 1)
    }

    pub fn end_session(&mut self) -> io::Result<()> {
        Command::EndSession.write(&mut self.stream)
    }
}
