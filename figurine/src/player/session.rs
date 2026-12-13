use super::PreparedPlayer;
use crate::network::Stream;
use protocol::{Command, LOCAL_PLAYER_ID};
use rust_synth_engine::{
    assignment::{self, Assignment},
    character::{Character, CharacterName},
    config,
    song::Song,
};
use std::error::Error;

fn receive_song(stream: &mut Stream) -> Result<Song, Box<dyn Error>> {
    let bytes = protocol::receive_song(stream, config::MAX_PROJECT_FILE_BYTES)?;
    Ok(Song::from_bytes(&bytes)?)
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
        let (id, number) = protocol::handshake(&mut stream, character.wire_id(), schedule)?;
        let name = CharacterName { character, number };
        if id != LOCAL_PLAYER_ID {
            log::info!("{name} connected.");
        }
        Ok(Self { stream, id, name })
    }

    pub(crate) fn run(self, leaving: impl Fn() -> bool) -> Result<(), Box<dyn Error>> {
        let Self {
            mut stream,
            id,
            name,
        } = self;
        let is_local_player = id == LOCAL_PLAYER_ID;
        let mut song = receive_song(&mut stream)?;
        // Only the first player renders the song's metronome.
        song.click_enabled &= is_local_player;
        let player = PreparedPlayer::new(&song, Some(&[]), name.character.instruments())?;
        let mut keep_voices = false;
        let mut pending = None;
        let mut scheduled_time = None;
        let mut reported = false;
        loop {
            match Command::read(&mut stream)? {
                Command::ReplaceSong => {
                    song = receive_song(&mut stream)?;
                    song.click_enabled &= is_local_player;
                    pending = None;
                    keep_voices = false;
                    protocol::send_ready(&mut stream)?;
                }
                Command::AssignTracks(tracks) => {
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
                    player.switch_at(time_us, Some(engine), keep_voices)?;
                    keep_voices = true;
                    if scheduled_time.is_none() {
                        player.play_at(time_us);
                    }
                    scheduled_time = Some(time_us);
                    reported = false;
                    if !is_local_player {
                        log::info!("Assignment scheduled at beat {beat:.3} (zero-based)");
                    }
                }
                Command::Hold { time_us } => {
                    player.switch_at(time_us, None, false)?;
                    keep_voices = false;
                    scheduled_time = Some(time_us);
                    reported = true;
                }
                Command::ConfirmAssignment => {
                    let applied = scheduled_time.is_some_and(|time| player.applied(time));
                    if applied && !reported && !is_local_player {
                        log::info!(
                            "{} applied its track assignment in the audio callback.",
                            name
                        );
                        reported = true;
                    }
                    protocol::send_applied(&mut stream, applied)?;
                }
                Command::EndSession => return Ok(()),
            }
        }
    }
}
