//! The conductor's connection to one local or remote player.
use crate::network::ConductorStream;
use engine::character::{Character, CharacterName};
use protocol::Command;
use std::{
    io,
    time::{Duration, Instant},
};

use crate::config::{CLOCK_PROBES, CONTROL_TIMEOUT, PREPARE_TIMEOUT};

/// Scheduling consumes a prepared part. A hold also needs audio confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AssignmentState {
    Unprepared,
    Prepared,
    Scheduled,
    AwaitingReply,
    Confirmed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::conductor) enum Membership {
    Waiting,
    Playing,
    Leaving,
}

pub(in crate::conductor) struct ConnectedPlayer {
    pub id: u8,
    pub extended: bool,
    pub level: protocol::volume::Level,
    pub name: CharacterName,
    pub membership: Membership,
    pub leave_requested: bool,
    pub schedule_preference: protocol::Schedule,
    stream: ConductorStream,
    clock_offset_us: i128,
    tracks: Vec<u8>,
    assignment: AssignmentState,
    // A heartbeat can be outstanding at any stage except AwaitingReply.
    heartbeat_pending: bool,
    announced: u64,
}

impl ConnectedPlayer {
    pub fn welcome(
        mut stream: ConductorStream,
        id: u8,
        wire_id: u8,
        level: protocol::volume::Level,
        schedule: protocol::Schedule,
        used_names: impl Iterator<Item = CharacterName>,
    ) -> io::Result<Self> {
        let character = Character::from_wire(wire_id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid character ID"))?;
        let name = CharacterName::available(character, used_names);
        protocol::send_welcome(&mut stream, id, name.number)?;
        Ok(Self {
            id,
            name,
            level,
            extended: false,
            schedule_preference: schedule,
            membership: Membership::Waiting,
            leave_requested: false,
            stream,
            clock_offset_us: 0,
            tracks: Vec::new(),
            assignment: AssignmentState::Unprepared,
            heartbeat_pending: false,
            announced: 0,
        })
    }

    /// Consume a pending heartbeat before issuing another ordered request.
    fn begin(&mut self, budget: Duration) -> io::Result<()> {
        if self.heartbeat_pending {
            self.receive_clock()?;
        }
        debug_assert_ne!(self.assignment, AssignmentState::AwaitingReply);
        self.stream.set_deadline(Instant::now() + budget);
        Ok(())
    }

    pub fn version(&mut self) -> io::Result<device::Report> {
        if !self.extended || self.assignment == AssignmentState::AwaitingReply {
            return Err(io::Error::other("player busy or legacy"));
        }
        self.begin(CONTROL_TIMEOUT)?;
        Command::Version.write(&mut self.stream)?;
        let text = protocol::session::read_player_report(&mut self.stream)?;
        Ok(serde_json::from_str(&text)?)
    }

    pub fn reload(&mut self, digest: &str) -> io::Result<()> {
        self.begin(PREPARE_TIMEOUT)?;
        Command::Reload(digest.into()).write(&mut self.stream)?;
        protocol::expect_ready(&mut self.stream)
    }

    pub fn send_song(&mut self, song: &[u8]) -> io::Result<()> {
        self.begin(PREPARE_TIMEOUT)?;
        protocol::send_song(&mut self.stream, song)
    }

    pub fn replace_song(&mut self, song: &[u8]) -> io::Result<()> {
        self.begin(PREPARE_TIMEOUT)?;
        Command::ReplaceSong.write(&mut self.stream)?;
        protocol::send_song(&mut self.stream, song)?;
        protocol::expect_ready(&mut self.stream)?;
        self.assignment = AssignmentState::Unprepared;
        Ok(())
    }

    pub fn assign_tracks(&mut self, tracks: Vec<u8>) -> io::Result<()> {
        if self.tracks != tracks {
            self.tracks = tracks;
            self.assignment = AssignmentState::Unprepared;
        }
        self.prepare_tracks()
    }

    pub fn prepare_tracks(&mut self) -> io::Result<()> {
        if self.assignment != AssignmentState::Prepared {
            self.begin(PREPARE_TIMEOUT)?;
            protocol::assign_tracks(&mut self.stream, &self.tracks)?;
            protocol::expect_ready(&mut self.stream)?;
            self.assignment = AssignmentState::Prepared;
        }
        Ok(())
    }

    /// Poll from the host loop. No heartbeat may overtake a confirmation.
    pub fn heartbeat(&mut self, due: bool) -> io::Result<()> {
        if self.assignment == AssignmentState::AwaitingReply {
            return Ok(());
        }
        if due && !self.heartbeat_pending {
            let budget = if self.membership == Membership::Waiting {
                PREPARE_TIMEOUT
            } else {
                CONTROL_TIMEOUT
            };
            self.begin(budget)?;
            Command::ReadClock.write(&mut self.stream)?;
            self.heartbeat_pending = true;
        }
        if self.heartbeat_pending && self.stream.has_reply(protocol::CLOCK_BYTES)? {
            self.receive_clock()?;
        }
        Ok(())
    }

    fn receive_clock(&mut self) -> io::Result<u64> {
        self.heartbeat_pending = false;
        let (time, leaving) = protocol::read_clock(&mut self.stream)?;
        if leaving && self.id != protocol::LOCAL_PLAYER_ID {
            self.request_leave();
        }
        Ok(time)
    }

    /// Repeated heartbeat flags and controller requests share a single departure.
    pub fn request_leave(&mut self) -> bool {
        if self.leave_requested || self.membership == Membership::Leaving {
            return false;
        }
        self.leave_requested = true;
        log::info!(
            "Departure requested for {} ({}).",
            self.name,
            self.schedule_preference
        );
        true
    }

    pub fn sync_clock(&mut self, epoch: Instant) -> io::Result<()> {
        self.begin(CONTROL_TIMEOUT)?;
        let started = Instant::now();
        let mut shortest_round_trip = u64::MAX;
        // The shortest round trip gives the least delayed midpoint estimate.
        for _ in 0..CLOCK_PROBES {
            let before = epoch.elapsed().as_micros() as u64;
            Command::ReadClock.write(&mut self.stream)?;
            let remote = self.receive_clock()?;
            let round_trip = epoch.elapsed().as_micros() as u64 - before;
            if round_trip < shortest_round_trip {
                shortest_round_trip = round_trip;
                self.clock_offset_us = i128::from(remote) - i128::from(before + round_trip / 2);
            }
            // Keep a valid sample on slower links instead of starting a late probe.
            if started.elapsed() >= CONTROL_TIMEOUT / 2 {
                break;
            }
        }
        Ok(())
    }

    pub fn schedule(
        &mut self,
        conductor_time: u64,
        position: Option<(f64, protocol::transport::TempoPercent)>,
    ) -> io::Result<()> {
        if position.is_some() && self.assignment != AssignmentState::Prepared {
            return Err(io::Error::other("Cannot schedule an unprepared part"));
        }
        self.begin(CONTROL_TIMEOUT)?;
        let local_time = u64::try_from(i128::from(conductor_time) + self.clock_offset_us)
            .map_err(|_| io::Error::other("Scheduled time outside player clock range"))?;
        let command = match position {
            Some((beat, tempo)) => Command::Schedule {
                tempo,
                time_us: local_time,
                beat,
            },
            None => Command::Hold {
                time_us: local_time,
            },
        };
        command.write(&mut self.stream)?;
        self.assignment = AssignmentState::Scheduled;
        Ok(())
    }

    pub fn has_applied_assignment(&mut self) -> io::Result<bool> {
        use AssignmentState::*;
        match self.assignment {
            Confirmed => return Ok(true),
            Prepared | Unprepared => return Err(io::Error::other("No scheduled assignment")),
            Scheduled => {
                self.begin(CONTROL_TIMEOUT)?;
                Command::ConfirmAssignment.write(&mut self.stream)?;
                self.assignment = AwaitingReply;
            }
            AwaitingReply => {}
        }
        if !self.stream.has_reply(1)? {
            return Ok(false);
        }
        let applied = protocol::read_applied(&mut self.stream)?;
        self.assignment = if applied { Confirmed } else { Scheduled };
        Ok(applied)
    }

    pub fn peer_ip(&self) -> Option<std::net::IpAddr> {
        self.stream.peer_ip()
    }

    // Unacknowledged messages can be sent while waiting for a reply. Keep
    // that exchange's original deadline, even if a slider changes repeatedly.
    fn begin_notification(&mut self) {
        if !self.heartbeat_pending && self.assignment != AssignmentState::AwaitingReply {
            self.stream.set_deadline(Instant::now() + CONTROL_TIMEOUT);
        }
    }

    pub fn send_volume(&mut self, band: protocol::volume::BandVolume) -> io::Result<()> {
        self.begin_notification();
        Command::Volume(protocol::volume::Levels {
            band,
            player: self.level,
        })
        .write(&mut self.stream)
    }

    pub fn announce(&mut self, revision: u64, state: &protocol::BandState) -> io::Result<()> {
        if self.announced != revision {
            self.begin_notification();
            state.write(&mut self.stream)?;
            self.announced = revision;
        }
        Ok(())
    }
    pub fn send_end(&mut self, deadline: Instant) -> io::Result<()> {
        self.notify_end(deadline, false)
    }
    pub fn notify_end(&mut self, deadline: Instant, rediscover: bool) -> io::Result<()> {
        self.stream.set_deadline(deadline);
        if rediscover {
            Command::Rediscover
        } else {
            Command::EndSession
        }
        .write(&mut self.stream)
    }

    pub fn confirm_end(&mut self) -> io::Result<()> {
        // Ordered replies already in flight precede the final acknowledgement.
        if self.heartbeat_pending {
            self.receive_clock()?;
        } else if self.assignment == AssignmentState::AwaitingReply {
            protocol::read_applied(&mut self.stream)?;
        }
        protocol::session::expect_end(&mut self.stream)
    }

    pub fn end_session(&mut self) -> io::Result<()> {
        self.send_end(Instant::now() + CONTROL_TIMEOUT)?;
        self.confirm_end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{FigurineConnector, TcpConnector};

    #[test]
    fn volume_does_not_reset_an_outstanding_reply_timeout() {
        struct Stream(std::io::Sink);
        impl std::io::Read for Stream {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                unreachable!()
            }
        }
        impl std::io::Write for Stream {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.write(buf)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl crate::network::ConductorIo for Stream {
            fn set_deadline(&mut self, _: Instant) {
                panic!("unexpected deadline change")
            }
            fn has_reply(&mut self, _: usize) -> io::Result<bool> {
                Ok(false)
            }
        }
        let mut player = ConnectedPlayer::welcome(
            Box::new(Stream(io::sink())),
            2,
            2,
            Default::default(),
            protocol::Schedule::NextNote,
            std::iter::empty(),
        )
        .unwrap();
        player.heartbeat_pending = true;
        player.send_volume(Default::default()).unwrap();
        player.heartbeat_pending = false;
        player.assignment = AssignmentState::AwaitingReply;
        player.send_volume(Default::default()).unwrap();
    }

    #[test]
    fn final_ack_follows_an_outstanding_clock_or_assignment_reply() {
        let connector = TcpConnector::new("127.0.0.1:0".parse().unwrap());
        for clock in [true, false] {
            let (mut client, server) = connector.connect_local_player().unwrap();
            let mut player = ConnectedPlayer::welcome(
                server,
                2,
                2,
                Default::default(),
                protocol::Schedule::NextNote,
                std::iter::empty(),
            )
            .unwrap();
            if clock {
                player.heartbeat_pending = true;
                protocol::send_clock(&mut client, 123, false).unwrap();
            } else {
                player.assignment = AssignmentState::AwaitingReply;
                protocol::send_applied(&mut client, false).unwrap();
            }
            player.send_end(Instant::now() + CONTROL_TIMEOUT).unwrap();
            protocol::session::acknowledge_end(&mut client).unwrap();
            player.confirm_end().unwrap();
        }
    }
}
