//! The conductor's connection to one local or remote player.
use crate::character::CharacterName;
use crate::network::Stream;
use protocol::Command;
use std::{io, time::Instant};

const CLOCK_PROBES: usize = 8;

pub(super) struct ConnectedPlayer {
    pub id: u8,
    pub name: CharacterName,
    stream: Stream,
    clock_offset_us: i128,
}

impl ConnectedPlayer {
    pub fn welcome(
        mut stream: Stream,
        id: u8,
        used_names: impl Iterator<Item = CharacterName>,
    ) -> io::Result<Self> {
        let character =
            crate::character::Character::from_wire(protocol::receive_hello(&mut stream)?)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "Invalid character ID")
                })?;
        let name = CharacterName::available(character, used_names);
        protocol::send_welcome(&mut stream, id, name.number)?;
        Ok(Self {
            id,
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
        protocol::expect_ready(&mut self.stream)
    }

    pub fn assign_tracks(&mut self, tracks: Vec<u8>) -> io::Result<()> {
        Command::AssignTracks(tracks).write(&mut self.stream)?;
        protocol::expect_ready(&mut self.stream)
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
            .map_err(|_| io::Error::other("Scheduled time outside player clock range"))?;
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

    pub fn has_applied_assignment(&mut self) -> io::Result<bool> {
        Command::ConfirmAssignment.write(&mut self.stream)?;
        protocol::read_applied(&mut self.stream)
    }

    pub fn end_session(&mut self) -> io::Result<()> {
        Command::EndSession.write(&mut self.stream)
    }
}
