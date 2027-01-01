//! Load song data and coordinate changes between songs.
use super::{
    Conductor, Result,
    playback::{Change, Playback},
};
use engine::{assignment::AssignmentTrack, character::Character, song::Song};
use protocol::Schedule;
use std::time::Duration;

// Sampling the tempo map at this rate gives offsets in conductor microseconds.
const CLOCK_RATE: u32 = Duration::from_secs(1).as_micros() as u32;

pub(super) struct QueuedSong {
    pub song: SessionSong,
    pub schedule: Schedule,
    not_before_us: u64,
}

pub(super) struct SessionSong {
    pub(super) name: String,
    pub(super) score: Song,
    pub(super) bytes: Vec<u8>,
    pub(super) tracks: Vec<AssignmentTrack>,
    /// The conducting player for this arrangement, including an incoming transfer.
    pub(super) lead_player: Option<u8>,
    pub(super) tempo: engine::tempo::TempoMap,
}

impl SessionSong {
    pub(super) fn check_tempo(&self, percent: u8) -> Result<()> {
        if percent != 100 && self.score.has_recordings() {
            return Err(
                "Recorded tracks require 100% tempo. Reset the tempo before playing this song."
                    .into(),
            );
        }
        Ok(())
    }

    pub(super) fn loop_length_us(&self) -> u64 {
        self.tempo.length_samples(self.score.settings, CLOCK_RATE) as u64
    }

    pub(super) fn offset_us(&self, beat: f64) -> u64 {
        (self
            .tempo
            .sample_at(beat, self.score.settings.bpm, CLOCK_RATE) as u64)
            .min(self.loop_length_us() - 1)
    }

    pub(super) fn beat_at(&self, offset_us: u64) -> f64 {
        self.tempo.beat_at(
            offset_us as f64 / f64::from(CLOCK_RATE),
            self.score.settings.bpm,
        )
    }

    pub(super) fn load(name: &str, owner: Option<(u8, Character)>) -> Result<Self> {
        if let Some((_, character)) = owner {
            character.require_song(name)?;
        }
        let song = engine::storage::songs::get(name)
            .map_err(|error| format!("Could not load {name:?}: {error}"))?;
        let song_bytes = song.to_bytes()?;
        let tempo = engine::tempo::TempoMap::new(&song.tempo_changes);
        let tracks = AssignmentTrack::from_song(&song)?;
        if tracks.is_empty() {
            return Err("No playable tracks. Check notes, mute, solo and track levels.".into());
        }
        Ok(Self {
            name: name.to_owned(),
            score: song,
            bytes: song_bytes,
            tracks,
            lead_player: owner.map(|(id, _)| id),
            tempo,
        })
    }
}

impl Conductor {
    pub(super) fn queue_song(
        &mut self,
        name: &str,
        schedule: Schedule,
        lead: Duration,
    ) -> Result<()> {
        if self.transfer.is_some() {
            return Err("Leadership change in progress".into());
        }
        if self.next_song.is_some() {
            return Err("A song change is already queued".into());
        }
        let owner = self
            .owner()
            .map(|character| (self.announcement.state.leader, character));
        let mut next = SessionSong::load(name, owner)?;
        next.check_tempo(self.song.tempo.percent())?;
        if next.score.has_recordings() && self.band.players.iter().any(|p| !p.extended) {
            return Err("Update legacy players before selecting a song with recorded audio".into());
        }
        next.tempo.set_percent(self.song.tempo.percent());
        let not_before_us = (self.epoch.elapsed() + lead).as_micros() as u64;
        self.next_song = Some(QueuedSong {
            song: next,
            schedule,
            not_before_us,
        });
        log::info!("Song change queued: {name} ({schedule}).");
        Ok(())
    }

    pub(super) fn install_song(&mut self, next: SessionSong) -> Result<SessionSong> {
        self.band
            .contact_players("song change", |player| player.replace_song(&next.bytes))?;
        let previous = std::mem::replace(&mut self.song, next);
        self.band.reassign_tracks(&self.song)?;
        Ok(previous)
    }

    pub(super) fn apply_song_change(&mut self) -> Result<()> {
        if self.scheduled_handoff.is_some() {
            return Ok(());
        }
        let Some(QueuedSong {
            song: next,
            schedule,
            not_before_us,
        }) = self.next_song.take()
        else {
            return Ok(());
        };
        let previous = self.install_song(next)?;
        if self.playback.is_running() {
            self.schedule_playback(
                schedule,
                Change::Song {
                    outgoing: Box::new(previous),
                    not_before_us,
                },
            )?;
        } else {
            self.playback = Playback::Stopped;
            log::info!("Song selected: {}.", self.song.name);
        }
        Ok(())
    }
}

impl Conductor {
    pub(super) fn check_content(&mut self) -> Result<()> {
        if !matches!(self.playback, Playback::Stopped)
            || self.scheduled_handoff.is_some()
            || self.transfer.is_some()
            || self.next_song.is_some()
            || std::time::Instant::now() < self.next_content_check
        {
            return Ok(());
        }
        self.next_content_check = std::time::Instant::now() + Duration::from_secs(3);
        if device::home().is_none()
            || self
                .band
                .players
                .iter()
                .any(|p| !p.extended || p.membership != super::band::Membership::Playing)
        {
            return Ok(());
        }
        // A member can already be current, e.g. after an offline solo session.
        let mut reports = Vec::new();
        self.band.contact_players("content inventory", |p| {
            reports.push((p.id, p.version()?));
            Ok(())
        })?;
        let Some(offer) = reports.iter().find_map(|(_, r)| r.offer.as_ref()) else {
            return Ok(());
        };
        if !offer.valid()
            || reports
                .iter()
                .any(|(_, r)| r.content_digest != offer.digest && r.offer.as_ref() != Some(offer))
        {
            return Ok(());
        }
        self.band.contact_players("content reload", |p| {
            if reports
                .iter()
                .any(|(id, r)| *id == p.id && r.offer.as_ref() == Some(offer))
            {
                p.reload(&offer.digest)?;
            }
            Ok(())
        })?;
        let owner = self.owner().map(|c| (self.announcement.state.leader, c));
        let mut song = SessionSong::load(&self.song.name, owner)?;
        song.check_tempo(self.song.tempo.percent())?;
        song.tempo.set_percent(self.song.tempo.percent());
        self.install_song(song)?;
        log::info!("Content {} activated", offer.version);
        Ok(())
    }
}
