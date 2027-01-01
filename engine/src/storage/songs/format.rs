//! Song files own the instrument description on each track. The live mixer
//! and network session still use slots so several loops can share a synth.
use crate::{
    config,
    input::{InputConfig, InputId, NoteRoute},
    instrument::{DrumRange, Instrument},
    instrument_type::TrackRole,
    looper::{LoopSettings, RecordedEvent},
    presets::InstrumentKind,
    song::{Song, SongTrack},
    tempo::TempoChange,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub(super) struct SongFile<'a> {
    pub(super) version: u32,
    note_routes: Option<Vec<NoteRoute>>,
    inputs: Option<Vec<InputConfig>>,
    sample_rate: u32,
    settings: LoopSettings,
    #[serde(default)]
    time_signature: crate::tempo::TimeSignature,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tempo_changes: Vec<TempoChange>,
    click_enabled: bool,
    click_solo: bool,
    selected_instrument: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    standalone_synths: Vec<Instrument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mixer_order: Vec<u8>,
    tracks: Vec<Track<'a>>,
}

#[derive(Serialize, Deserialize)]
struct Track<'a> {
    id: u8,
    name: String,
    kind: InstrumentKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    drum_map: Vec<DrumRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mixer_slot: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<TrackRole>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    requires_polyphony: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    assignment_priority: u8,
    input: Option<InputId>,
    muted: bool,
    solo: bool,
    volume: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio: Option<crate::storage::audio::Stem>,
    #[serde(default)]
    events: std::borrow::Cow<'a, [RecordedEvent]>,
}

fn is_zero(priority: &u8) -> bool {
    *priority == 0
}

impl<'a> SongFile<'a> {
    pub(super) fn from_song(song: &'a Song) -> Result<Self, String> {
        song.validate()?;
        let mut slots = Vec::new();
        let mut tracks = Vec::with_capacity(song.tracks.len());
        for t in &song.tracks {
            let slot = song
                .instrument(t.instrument_id)
                .expect("validated instrument");
            if !slots.contains(&slot.id) {
                slots.push(slot.id);
            }
            tracks.push(Track {
                id: t.id,
                name: slot.name.clone(),
                kind: slot.kind,
                drum_map: slot.drum_map.clone(),
                mixer_slot: (slot.id != t.id).then_some(slot.id),
                role: t.role,
                requires_polyphony: t.requires_polyphony,
                assignment_priority: t.assignment_priority,
                input: t.input,
                muted: t.muted,
                solo: t.solo,
                volume: t.volume,
                audio: t.audio.clone(),
                events: t.events.as_slice().into(),
            });
        }
        let standalone_synths: Vec<_> = song
            .instruments
            .iter()
            .filter(|i| !slots.contains(&i.id))
            .cloned()
            .collect();
        slots.extend(standalone_synths.iter().map(|i| i.id));
        let mut mixer_order: Vec<_> = song.instruments.iter().map(|i| i.id).collect();
        if mixer_order == slots {
            mixer_order.clear();
        }
        Ok(Self {
            version: config::SONG_FILE_VERSION,
            note_routes: song.note_routes.clone(),
            inputs: song.inputs.clone(),
            sample_rate: song.sample_rate,
            settings: song.settings,
            time_signature: song.time_signature,
            tempo_changes: song.tempo_changes.clone(),
            click_enabled: song.click_enabled,
            click_solo: song.click_solo,
            selected_instrument: song.selected_instrument,
            standalone_synths,
            mixer_order,
            tracks,
        })
    }

    pub(super) fn into_song(self) -> Result<Song, String> {
        let mut instruments = Vec::<Instrument>::new();
        let mut tracks = Vec::with_capacity(self.tracks.len());
        for t in self.tracks {
            let instrument_id = t.mixer_slot.unwrap_or(t.id);
            let slot = Instrument {
                id: instrument_id,
                name: t.name,
                kind: t.kind,
                drum_map: t.drum_map,
            };
            if let Some(other) = instruments.iter().find(|i| i.id == instrument_id) {
                if other != &slot {
                    return Err(format!(
                        "Tracks sharing mixer slot {instrument_id} have different instruments"
                    ));
                }
            } else {
                instruments.push(slot);
            }
            tracks.push(SongTrack {
                id: t.id,
                instrument_id,
                role: t.role,
                requires_polyphony: t.requires_polyphony,
                assignment_priority: t.assignment_priority,
                input: t.input,
                muted: t.muted,
                solo: t.solo,
                volume: t.volume,
                audio: t.audio,
                events: t.events.into_owned(),
            });
        }
        instruments.extend(self.standalone_synths);
        if !self.mixer_order.is_empty() {
            instruments.sort_by_key(|i| self.mixer_order.iter().position(|&id| id == i.id));
            if !instruments.iter().map(|i| i.id).eq(self.mixer_order) {
                return Err("Mixer order must list each synth exactly once".into());
            }
        }
        Ok(Song {
            version: config::PROJECT_FORMAT_VERSION,
            note_routes: self.note_routes,
            inputs: self.inputs,
            sample_rate: self.sample_rate,
            settings: self.settings,
            time_signature: self.time_signature,
            tempo_changes: self.tempo_changes,
            click_enabled: self.click_enabled,
            click_solo: self.click_solo,
            selected_instrument: self.selected_instrument,
            instruments,
            tracks,
        })
    }
}
