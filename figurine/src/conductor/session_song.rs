use super::{Conductor, Result, playback::Playback};
use crate::assignment::Track;
use rust_synth_engine::{config, song::Song};

pub(super) struct SessionSong {
    pub(super) name: String,
    pub(super) score: Song,
    pub(super) bytes: Vec<u8>,
    pub(super) tracks: Vec<Track>,
    pub(super) loop_length_us: u64,
}

impl SessionSong {
    pub(super) fn load(name: &str) -> Result<Self> {
        let song = crate::fetch::file_system::get_song(name)
            .map_err(|error| format!("Could not load {name}: {error}"))?;
        let song_bytes = serde_json::to_vec(&song)?;
        if song_bytes.len() as u64 > config::MAX_PROJECT_FILE_BYTES {
            return Err("Song exceeds the size limit".into());
        }
        let loop_length_us = song.settings.length_samples(1_000_000) as u64;
        let tracks = song
            .tracks
            .iter()
            .map(|track| {
                let slot = song
                    .instruments
                    .iter()
                    .find(|slot| slot.id == track.instrument_id)
                    .ok_or("Track references an unknown instrument")?;
                Ok(Track {
                    id: track.id,
                    kind: slot.instrument_type(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if tracks.is_empty() {
            return Err("A session needs at least one track".into());
        }
        Ok(Self {
            name: name.to_owned(),
            score: song,
            bytes: song_bytes,
            tracks,
            loop_length_us,
        })
    }
}

impl Conductor {
    pub(super) fn queue_song(&mut self, name: &str) -> Result<()> {
        if self.next_song.is_some() {
            return Err("A song change is already queued".into());
        }
        self.next_song = Some(SessionSong::load(name)?);
        log::info!("Song change queued: {name}.");
        Ok(())
    }

    pub(super) fn apply_song_change(&mut self) -> Result<()> {
        if self.scheduled_handoff.is_some() {
            return Ok(());
        }
        let Some(next) = self.next_song.take() else {
            return Ok(());
        };
        self.contact_players("song change", |player| player.replace_song(&next.bytes))?;
        let previous = std::mem::replace(&mut self.song, next);
        let name = self.song.name.clone();
        self.needs_assignment = true;
        self.prepare_until_ready()?;
        if self.playback.start_us().is_some() {
            let start = self.schedule_playback(Some((name, &previous)), None)?;
            self.playback = Playback::Running {
                start_us: start,
                last_reported_cycle: 0,
            };
        } else {
            self.playback = Playback::Held { offset_us: 0 };
            log::info!("Song selected: {name}.");
        }
        Ok(())
    }
}
