use super::AudioPlayer;
use crate::network::Stream;
use engine::{
    assignment::{self, Assignment},
    character::{Character, CharacterName},
    config,
    song::Song,
};
use protocol::{Command, LOCAL_PLAYER_ID};
use std::{error::Error, io};

/// The renderer accepts one change at a time. Acknowledgements can be polled repeatedly.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Playback {
    Idle,
    Starting,
    Playing,
    Pausing,
    Paused,
}

impl Playback {
    fn confirm(
        &mut self,
        take: impl FnOnce() -> Result<bool, Box<dyn Error>>,
    ) -> Result<bool, Box<dyn Error>> {
        let next = match self {
            Self::Idle => return Ok(false),
            Self::Playing | Self::Paused => return Ok(true),
            Self::Starting => Self::Playing,
            Self::Pausing => Self::Paused,
        };
        if !take()? {
            return Ok(false);
        }
        *self = next;
        Ok(true)
    }
}

fn connection_error(error: io::Error) -> io::Error {
    use io::ErrorKind::*;
    match error.kind() {
        WouldBlock | TimedOut => io::Error::new(TimedOut, "Timed out waiting for the conductor"),
        UnexpectedEof | ConnectionReset | BrokenPipe | ConnectionAborted => io::Error::new(
            error.kind(),
            format!("Conductor disconnected unexpectedly ({error})"),
        ),
        _ => error,
    }
}

fn receive_song(stream: &mut Stream, local: bool) -> Result<Song, Box<dyn Error>> {
    let bytes = protocol::receive_song(stream, config::MAX_PROJECT_FILE_BYTES)?;
    let mut song = Song::from_bytes(&bytes)?;
    // Only the conductor's local player renders the metronome.
    song.click_enabled &= local;
    Ok(song)
}

/// A player with an identity assigned by the conductor.
pub(crate) struct PlayerSession {
    stream: Stream,
    id: u8,
    pub(crate) name: CharacterName,
}

impl PlayerSession {
    pub(crate) fn join(
        mut stream: Stream,
        character: Character,
        schedule: protocol::Schedule,
    ) -> std::io::Result<Self> {
        let (id, number) = protocol::handshake(&mut stream, character.wire_id(), schedule)
            .map_err(connection_error)?;
        let name = CharacterName { character, number };
        if id != LOCAL_PLAYER_ID {
            log::info!("{name} connected.");
        }
        Ok(Self { stream, id, name })
    }

    pub(crate) fn run(
        self,
        leaving: impl Fn() -> bool,
        on_ready: impl FnOnce(),
    ) -> Result<(), Box<dyn Error>> {
        let Self {
            mut stream,
            id,
            name,
        } = self;
        let is_local_player = id == LOCAL_PLAYER_ID;
        let mut song = receive_song(&mut stream, is_local_player)?;
        let player = AudioPlayer::new(name.character.instruments())?;
        on_ready();
        let mut playback = Playback::Idle;
        let mut pending = None;
        loop {
            match Command::read(&mut stream).map_err(connection_error)? {
                Command::Schedule { .. } | Command::Hold { .. } | Command::ReplaceSong
                    if matches!(playback, Playback::Starting | Playback::Pausing) =>
                {
                    return Err("Previous audio change has not been confirmed".into());
                }
                Command::ReplaceSong => {
                    song = receive_song(&mut stream, is_local_player)?;
                    pending = None;
                    playback = Playback::Idle;
                    protocol::send_ready(&mut stream)?;
                }
                Command::AssignTracks(tracks) => {
                    // Release a superseded part before allocating its replacement.
                    drop(pending.take());
                    pending = Some(player.prepare_part(&song, &tracks)?);
                    if !is_local_player {
                        let part = Assignment {
                            player_id: id,
                            track_ids: tracks,
                        };
                        log::info!("\n{}", assignment::format_table(&song, &[part], |_| name));
                    }
                    protocol::send_ready(&mut stream)?;
                }
                Command::ReadClock => {
                    protocol::send_clock(&mut stream, player.now_us(), leaving())?
                }
                Command::Schedule {
                    time_us,
                    beat,
                    tempo,
                } => {
                    let mut engine = pending.take().ok_or("Missing assignment")?;
                    engine.set_tempo_percent(tempo.value());
                    engine.start_at_beat(beat);
                    player.switch_at(time_us, Some(engine), playback == Playback::Playing)?;
                    playback = Playback::Starting;
                    if !is_local_player {
                        log::info!("Assignment scheduled at beat {beat:.3} (zero-based)");
                    }
                }
                Command::Hold { time_us } => {
                    player.switch_at(time_us, None, false)?;
                    playback = Playback::Pausing;
                }
                Command::ConfirmAssignment => {
                    let starting = playback == Playback::Starting;
                    let applied = playback.confirm(|| player.take_confirmation())?;
                    if applied && starting && !is_local_player {
                        log::info!("{name} applied its track assignment in the audio callback.");
                    }
                    protocol::send_applied(&mut stream, applied)?;
                }
                Command::EndSession => {
                    // Once told to leave, never reconnect just because the reply was lost.
                    if let Err(error) = protocol::session::acknowledge_end(&mut stream) {
                        log::warn!("Could not acknowledge session end: {error}");
                    }
                    log::info!("{name} received the end of the session.");
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirming_twice_consumes_only_one_callback_message() {
        for (mut state, expected) in [
            (Playback::Starting, Playback::Playing),
            (Playback::Pausing, Playback::Paused),
        ] {
            assert!(!state.confirm(|| Ok(false)).unwrap());
            assert!(state.confirm(|| Ok(true)).unwrap());
            assert_eq!(state, expected);
            assert!(state.confirm(|| panic!("already confirmed")).unwrap());
        }
    }
}
