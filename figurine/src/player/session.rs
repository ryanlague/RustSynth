//! Translate conductor commands into local playback changes and replies.
use super::audio::AudioPlayer;
use crate::{network::Stream, player::Devices};
use engine::{
    assignment::{self, Assignment},
    character::{Character, CharacterName},
    config,
    live_engine::LiveEngine,
    song::Song,
};
use protocol::{Command, LOCAL_PLAYER_ID, transport::TempoPercent};
use std::{error::Error, io};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The renderer accepts one change at a time. Acknowledgements can be polled repeatedly.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Playback {
    Idle,
    Starting,
    Playing,
    Pausing,
    Superseding,
    Paused,
}

impl Playback {
    fn pending(self) -> bool {
        matches!(self, Self::Starting | Self::Pausing | Self::Superseding)
    }

    fn confirm(&mut self, take: impl FnOnce() -> Result<bool>) -> Result<bool> {
        let next = match self {
            Self::Idle => return Ok(false),
            Self::Playing | Self::Paused => return Ok(true),
            Self::Starting => Self::Playing,
            Self::Pausing => Self::Paused,
            Self::Superseding => Self::Pausing,
        };
        if !take()? {
            return Ok(false);
        }
        *self = next;
        Ok(next != Self::Pausing)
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

/// A player with an identity assigned by the conductor.
pub(crate) struct PlayerSession {
    stream: Stream,
    pub(crate) id: u8,
    pub(crate) name: CharacterName,
}

impl PlayerSession {
    pub(crate) fn join(
        mut stream: Stream,
        character: Character,
        schedule: protocol::Schedule,
        level: protocol::volume::Level,
    ) -> std::io::Result<Self> {
        let (id, number) = protocol::device_handshake(
            &mut stream,
            character.wire_id(),
            schedule,
            level,
            engine::config::SONG_FILE_VERSION,
        )
        .map_err(connection_error)?;
        let name = CharacterName { character, number };
        if id != LOCAL_PLAYER_ID {
            log::info!("{name} connected.");
        }
        Ok(Self { stream, id, name })
    }

    fn is_local(&self) -> bool {
        self.id == LOCAL_PLAYER_ID
    }

    fn receive_song(&mut self) -> Result<Song> {
        let bytes = protocol::receive_song(&mut self.stream, config::MAX_PROJECT_FILE_BYTES)?;
        let mut song = Song::from_bytes(&bytes)?;
        // Only the conductor's local player renders the metronome.
        song.click_enabled &= self.is_local();
        Ok(song)
    }

    pub(crate) fn run(
        self,
        devices: Devices,
        leaving: impl Fn() -> bool,
        on_ready: impl FnOnce(),
    ) -> Result<()> {
        // Local observers get the complete transport directly from the conductor.
        let remote = devices.observer.as_deref().filter(|_| !self.is_local());
        let mut session = ActiveSession::new(self, &devices)?;
        let mut replacing = false;
        devices.status.connected();
        crate::installation::ready()?;
        on_ready();
        loop {
            let was_pending = session.playback.pending();
            match Command::read(&mut session.player.stream).map_err(connection_error)? {
                Command::Reload(digest) => {
                    if session.playback == Playback::Playing {
                        return Err("Cannot reload during playback".into());
                    }
                    let song = devices
                        .recovery
                        .lock()
                        .unwrap()
                        .as_ref()
                        .filter(|state| state.stopped)
                        .map(|s| s.song.clone())
                        .ok_or("Content reload requires a stopped session")?;
                    session.require_confirmed()?;
                    crate::installation::apply(&digest, &song)?;
                    session
                        .audio
                        .set_instruments(session.player.name.character.instruments());
                    protocol::send_ready(&mut session.player.stream)?;
                }
                Command::Version => protocol::reply_text(
                    &mut session.player.stream,
                    &serde_json::to_string(&crate::installation::report())?,
                )?,
                Command::Volume(levels) => devices.volume.apply(levels),
                Command::BandState(state) => {
                    if state.stopped {
                        devices.status.rewind();
                    }
                    devices.status.leadership(state.leader == session.player.id);
                    if let Some(observer) = remote {
                        observer.transport(
                            &state.song,
                            None,
                            session.playback.pending(),
                            Character::from_wire(state.owner),
                        );
                    }
                    *devices.recovery.lock().unwrap() = Some(state);
                }
                Command::Rediscover => {
                    session.acknowledge_end();
                    if !devices.automatic {
                        return Ok(());
                    }
                    return Err(io::Error::new(
                        io::ErrorKind::ConnectionAborted,
                        "Host signed off",
                    )
                    .into());
                }
                Command::ReplaceSong => {
                    replacing = session.playback == Playback::Playing;
                    session.replace_song()?;
                }
                Command::AssignTracks(tracks) => {
                    if let Some(observer) = &devices.observer {
                        observer.assignment(&session.song, &tracks);
                    }
                    session.assign_tracks(tracks)?;
                }
                Command::ReadClock => {
                    protocol::send_clock(
                        &mut session.player.stream,
                        session.audio.now_us(),
                        leaving(),
                    )?;
                }
                Command::Schedule {
                    time_us,
                    beat,
                    tempo,
                } => {
                    session.schedule(time_us, beat, tempo)?;
                    if replacing {
                        let remaining = time_us.saturating_sub(session.audio.now_us());
                        devices
                            .status
                            .song_scheduled(std::time::Duration::from_micros(remaining));
                        replacing = false;
                    }
                }
                Command::Hold { time_us } => session.hold(time_us)?,
                Command::ConfirmAssignment => session.confirm_assignment()?,
                Command::EndSession => {
                    session.acknowledge_end();
                    return Ok(());
                }
            }
            // Only the conductor can confirm that every player has switched.
            if !was_pending
                && session.playback.pending()
                && let Some(observer) = remote
            {
                observer.handoff_started();
            }
        }
    }
}

/// Created once the initial song and audio device are ready.
struct ActiveSession {
    pending: Option<Box<LiveEngine>>,
    playback: Playback,
    audio: AudioPlayer,
    song: Song,
    player: PlayerSession,
}

impl ActiveSession {
    fn new(mut player: PlayerSession, devices: &Devices) -> Result<Self> {
        let song = player.receive_song()?;
        let audio = AudioPlayer::new(
            player.name.character.instruments(),
            devices.status.clone(),
            &devices.volume,
            (devices.audio)()?,
        )?;
        Ok(Self {
            pending: None,
            playback: Playback::Idle,
            audio,
            song,
            player,
        })
    }

    fn require_confirmed(&self) -> Result<()> {
        if self.playback.pending() {
            return Err("Previous audio change has not been confirmed".into());
        }
        Ok(())
    }

    fn replace_song(&mut self) -> Result<()> {
        self.require_confirmed()?;
        self.song = self.player.receive_song()?;
        self.pending = None;
        self.playback = Playback::Idle;
        protocol::send_ready(&mut self.player.stream)?;
        Ok(())
    }

    fn assign_tracks(&mut self, tracks: Vec<u8>) -> Result<()> {
        // Release a superseded part before allocating its replacement.
        drop(self.pending.take());
        self.pending = Some(self.audio.prepare_part(&self.song, &tracks)?);
        if !self.player.is_local() {
            let part = Assignment {
                player_id: self.player.id,
                track_ids: tracks,
            };
            log::info!(
                "\n{}",
                assignment::format_table(&self.song, &[part], |_| self.player.name)
            );
        }
        protocol::send_ready(&mut self.player.stream)?;
        Ok(())
    }

    fn schedule(&mut self, time_us: u64, beat: f64, tempo: TempoPercent) -> Result<()> {
        self.require_confirmed()?;
        let mut engine = self.pending.take().ok_or("Missing assignment")?;
        engine.set_tempo_percent(tempo.value());
        engine.start_at_beat(beat);
        self.audio
            .switch_at(time_us, Some(engine), self.playback == Playback::Playing)?;
        self.playback = Playback::Starting;
        if !self.player.is_local() {
            log::info!("Assignment scheduled at beat {beat:.3} (zero-based)");
        }
        Ok(())
    }

    fn hold(&mut self, time_us: u64) -> Result<()> {
        let next = match self.playback {
            Playback::Superseding => return Err("Stop already pending".into()),
            Playback::Starting | Playback::Pausing => Playback::Superseding,
            _ => Playback::Pausing,
        };
        self.audio.switch_at(time_us, None, false)?;
        self.playback = next;
        Ok(())
    }

    fn confirm_assignment(&mut self) -> Result<()> {
        let starting = self.playback == Playback::Starting;
        let applied = self.playback.confirm(|| self.audio.take_confirmation())?;
        if applied && starting && !self.player.is_local() {
            log::info!(
                "{} applied its track assignment in the audio callback.",
                self.player.name
            );
        }
        protocol::send_applied(&mut self.player.stream, applied)?;
        Ok(())
    }

    fn acknowledge_end(&mut self) {
        // Once told to leave, never reconnect just because the reply was lost.
        if let Err(error) = protocol::session::acknowledge_end(&mut self.player.stream) {
            log::warn!("Could not acknowledge session end: {error}");
        }
        log::info!("{} received the end of the session.", self.player.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_waits_for_both_the_superseded_change_and_silence() {
        let mut state = Playback::Superseding;
        assert!(!state.confirm(|| Ok(true)).unwrap());
        assert!(!state.confirm(|| Ok(false)).unwrap());
        assert!(state.confirm(|| Ok(true)).unwrap());
        assert_eq!(state, Playback::Paused);
    }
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
