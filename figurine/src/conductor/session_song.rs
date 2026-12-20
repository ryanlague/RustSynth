use super::{
    Conductor, Result,
    playback::{Change, Playback},
};
use protocol::Schedule;
use rust_synth_engine::{assignment::AssignmentTrack, song::Song};

pub(super) struct SessionSong {
    pub(super) name: String,
    pub(super) score: Song,
    pub(super) bytes: Vec<u8>,
    pub(super) tracks: Vec<AssignmentTrack>,
    pub(super) tempo: rust_synth_engine::tempo::TempoMap,
}

impl SessionSong {
    pub(super) fn loop_length_us(&self) -> u64 {
        self.tempo.length_samples(self.score.settings, 1_000_000) as u64
    }

    pub(super) fn offset_us(&self, beat: f64) -> u64 {
        (self
            .tempo
            .sample_at(beat, self.score.settings.bpm, 1_000_000) as u64)
            .min(self.loop_length_us() - 1)
    }

    pub(super) fn beat_at(&self, offset_us: u64) -> f64 {
        self.tempo
            .beat_at(offset_us as f64 / 1_000_000.0, self.score.settings.bpm)
    }

    pub(super) fn load(name: &str) -> Result<Self> {
        let song = rust_synth_engine::storage::songs::get(name)
            .map_err(|error| format!("Could not load {name:?}: {error}"))?;
        let song_bytes = song.to_bytes()?;
        let tempo = rust_synth_engine::tempo::TempoMap::new(&song.tempo_changes);
        let tracks = AssignmentTrack::from_song(&song)?;
        if tracks.is_empty() {
            return Err("No playable tracks. Check notes, mute, solo and track levels.".into());
        }
        Ok(Self {
            name: name.to_owned(),
            score: song,
            bytes: song_bytes,
            tracks,
            tempo,
        })
    }
}

impl Conductor {
    pub(super) fn queue_song(&mut self, name: &str, schedule: Schedule) -> Result<()> {
        if self.next_song.is_some() {
            return Err("A song change is already queued".into());
        }
        let mut next = SessionSong::load(name)?;
        next.tempo.set_percent(self.song.tempo.percent());
        self.next_song = Some((next, schedule));
        log::info!("Song change queued: {name} ({schedule}).");
        Ok(())
    }

    pub(super) fn apply_song_change(&mut self) -> Result<()> {
        if self.scheduled_handoff.is_some() {
            return Ok(());
        }
        let Some((next, schedule)) = self.next_song.take() else {
            return Ok(());
        };
        self.band
            .contact_players("song change", |player| player.replace_song(&next.bytes))?;
        let previous = std::mem::replace(&mut self.song, next);
        self.band.reassign_tracks(&self.song)?;
        if self.playback.is_running() {
            self.schedule_playback(
                schedule,
                Change::Song {
                    outgoing: &previous,
                },
            )?;
        } else {
            self.playback = Playback::Held { offset_us: 0 };
            log::info!("Song selected: {}.", self.song.name);
        }
        Ok(())
    }
}
