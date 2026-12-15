//! Prepared on the UI thread. The device callback only advances the voices.
use crate::{
    config,
    live_engine::{LiveEngine, LoopMonitor, SequenceEdit, SynthSettings},
    looper::Velocity,
    song::Song,
    synth::Synth,
    synth_event::SynthEvent,
};
use rust_synth_engine::{instrument_set::InstrumentSet, oscillator::LayerTap};

pub(crate) struct Region {
    start: f64,
    end: f64,
    samples: std::ops::Range<usize>,
}

/// Auditions use one preallocated voice and a short gap between attacks.
pub(crate) struct PhrasePreview {
    synth: Synth,
    sound: SynthSettings,
    note: rust_synth_engine::note::Note,
    rate: u32,
    remaining: usize,
    group: usize,
    step: usize,
    single: bool,
}

impl PhrasePreview {
    fn pending(&self) -> bool {
        !self.single
            && self
                .sound
                .phrase
                .as_ref()
                .is_some_and(|p| self.group < p.cycle_len())
    }
    fn render(&mut self, tap: &mut impl LayerTap) -> f32 {
        if self.remaining == 0 && (self.group == 0 || self.pending()) {
            if !self.single
                && let Some(phrase) = self.sound.phrase.as_ref()
            {
                self.step = phrase.index(0, self.group);
            }
            self.synth.set_tone(
                self.sound.filter,
                self.sound.body_resonance,
                self.sound.step(self.step),
            );
            self.synth
                .play_note(&self.note, config::LIVE_GLOBAL_AMPLITUDE, self.rate);
            self.remaining =
                ((self.note.duration_sec + 0.05) * f64::from(self.rate)).round() as usize;
            self.group += 1;
        }
        self.remaining = self.remaining.saturating_sub(1);
        tap.source(0, self.sound.amplitude);
        (self.synth.next_sample_with_layers(self.rate, tap) * self.sound.amplitude) as f32
    }
}

pub(crate) enum Preview {
    Phrase(Box<PhrasePreview>),
    Note {
        synth: Box<Synth>,
        gain: f64,
        rate: u32,
        design_pitch: Option<u8>,
    },
    Song {
        players: Vec<LiveEngine>,
        design_source: Option<u8>,
        region: Option<Region>,
    },
}

pub(super) fn solo_song(song: &Song, id: u8) -> Result<Song, String> {
    let mut solo = song.clone();
    solo.tracks.retain(|t| t.id == id);
    let track = solo.tracks.first_mut().ok_or("Select a track")?;
    track.muted = false;
    track.solo = false;
    Ok(solo)
}
impl Preview {
    pub fn phrase(
        sound: SynthSettings,
        pitch: u8,
        velocity: Velocity,
        duration: f64,
        rate: u32,
        selected: Option<usize>,
    ) -> Self {
        Self::Phrase(Box::new(PhrasePreview {
            synth: Synth::new(1, sound.oscillators, crate::synth::VoiceMode::Polyphonic),
            sound,
            rate,
            remaining: 0,
            group: 0,
            step: selected.unwrap_or(0),
            single: selected.is_some(),
            note: rust_synth_engine::note::Note {
                frequency: Self::frequency(sound, pitch),
                start_sec: 0.,
                duration_sec: duration,
                amplitude: 1.,
                velocity,
                env: sound.env,
            },
        }))
    }

    pub fn note(
        sound: SynthSettings,
        pitch: u8,
        gain: f64,
        velocity: Velocity,
        duration: f64,
        rate: u32,
    ) -> Self {
        let hz = Self::frequency(sound, pitch);
        let mut synth = Synth::new(1, sound.oscillators, sound.mode);
        synth.set_tone(sound.filter, sound.body_resonance, sound.step(0));
        let note = rust_synth_engine::note::Note {
            frequency: hz,
            start_sec: 0.0,
            duration_sec: duration,
            amplitude: gain,
            velocity,
            env: sound.env,
        };
        synth.play_note(&note, config::LIVE_GLOBAL_AMPLITUDE, rate);
        Self::Note {
            synth: Box::new(synth),
            gain: sound.amplitude,
            design_pitch: None,
            rate,
        }
    }

    fn frequency(sound: SynthSettings, pitch: u8) -> f64 {
        let shifted = (i16::from(pitch) + 12 * i16::from(sound.octave_shift)).clamp(0, 127);
        440.0 * 2f64.powf(f64::from(shifted - 69) / 12.0)
    }

    pub fn design_note(
        sound: SynthSettings,
        pitch: u8,
        velocity: Velocity,
        duration: f64,
        rate: u32,
    ) -> Self {
        let mut note = Self::note(sound, pitch, 1., velocity, duration, rate);
        if let Self::Note { design_pitch, .. } = &mut note {
            *design_pitch = Some(pitch);
        }
        note
    }

    pub fn design_track(
        song: &Song,
        id: u8,
        sound: SynthSettings,
        rate: u32,
        beat: f64,
    ) -> Result<Self, String> {
        let track = song
            .tracks
            .iter()
            .find(|t| t.id == id)
            .ok_or("Select a track")?;
        let source = track.instrument_id;
        if !song
            .instrument(source)
            .is_some_and(|i| i.drum_map.is_empty())
        {
            return Err("Use Drum Kit Editor for grouped drums".into());
        }
        if track.events.is_empty() {
            return Err(format!("Track {id} has no notes yet"));
        }
        // The preview owns its routing. Explicit solo auditions work even on muted tracks.
        let solo = solo_song(song, id)?;
        let mut preview = Self::song(
            &solo,
            rate,
            beat,
            &[(vec![id], InstrumentSet::default())],
            &[(source, sound)],
        )?;
        if let Self::Song { design_source, .. } = &mut preview {
            *design_source = Some(source);
        }
        Ok(preview)
    }

    pub fn song(
        song: &Song,
        rate: u32,
        beat: f64,
        parts: &[(Vec<u8>, InstrumentSet)],
        patches: &[(u8, SynthSettings)],
    ) -> Result<Self, String> {
        Self::arrangement(song, rate, beat, parts, patches, None)
    }
    pub(super) fn arrangement(
        song: &Song,
        rate: u32,
        beat: f64,
        parts: &[(Vec<u8>, InstrumentSet)],
        patches: &[(u8, SynthSettings)],
        kit: Option<&rust_synth_engine::instrument_set::KitFile>,
    ) -> Result<Self, String> {
        song.validate()?;
        if parts.is_empty() {
            return Err("Select at least one player".into());
        }
        let mut players = Vec::with_capacity(parts.len());
        let has_solo = song.tracks.iter().any(|t| t.solo);
        for (ids, set) in parts {
            let audible: Vec<_> = ids
                .iter()
                .copied()
                .filter(|id| {
                    song.tracks
                        .iter()
                        .any(|t| t.id == *id && !t.muted && (!has_solo || t.solo))
                })
                .collect();
            if audible.is_empty() {
                continue;
            }
            let mut engine =
                song.prepare_for_player(Some(&audible), rate, LoopMonitor::headless(), *set)?;
            engine.handle(SynthEvent::SetClick(false));
            engine.handle(SynthEvent::SoloClick(false));
            for &(id, settings) in patches {
                engine.edit_synth(id, settings);
            }
            if let Some(kit) = kit {
                engine.apply_preview_kit(song, kit)?;
            }
            engine.start_at_beat(beat);
            players.push(*engine);
        }
        if players.is_empty() {
            return Err("No audible tracks. Check mute and solo in the mixer.".into());
        }
        Ok(Self::Song {
            players,
            design_source: None,
            region: None,
        })
    }

    pub fn set_region(&mut self, range: Option<(f64, f64)>) {
        if let Self::Song {
            players, region, ..
        } = self
        {
            *region = range.map(|(start, end)| Region {
                start,
                end,
                samples: players[0].preview_samples(start, end),
            });
        }
    }

    pub fn beat(&self) -> Option<f64> {
        match self {
            Self::Song { players, .. } => players.first().map(|engine| engine.playback_beat()),
            Self::Note { .. } | Self::Phrase(_) => None,
        }
    }

    pub fn next(&mut self) -> f32 {
        self.render(&mut ())
    }

    fn render(&mut self, tap: &mut impl LayerTap) -> f32 {
        match self {
            Self::Phrase(p) => p.render(tap),
            Self::Note {
                synth, gain, rate, ..
            } => {
                tap.source(0, *gain);
                (synth.next_sample_with_layers(*rate, tap) * *gain) as f32
            }
            Self::Song {
                players, region, ..
            } => players
                .iter_mut()
                .map(|engine| {
                    if let Some(r) = region.as_ref()
                        && !r.samples.contains(&engine.preview_position())
                    {
                        engine.seek_preview(r.samples.start);
                    }
                    let mut stereo = [0.0; 2];
                    engine.next_frame_with_layers(&mut stereo, tap);
                    stereo[0]
                })
                .sum(),
        }
    }
}

/// Auditioning a key must not replace or pause the running sequence.
#[derive(Default)]
pub(crate) struct PreviewMix {
    song: Option<Preview>,
    audition: Option<Preview>,
}
impl PreviewMix {
    // Return displaced audio so the UI can drop it after releasing the renderer lock.
    pub fn replace(&mut self, sound: Option<Preview>) -> Self {
        match sound {
            Some(Preview::Note { .. } | Preview::Phrase(_)) => Self {
                audition: std::mem::replace(&mut self.audition, sound),
                song: None,
            },
            _ => std::mem::replace(
                self,
                Self {
                    song: sound,
                    audition: None,
                },
            ),
        }
    }
    pub fn beat(&self) -> Option<f64> {
        self.song.as_ref()?.beat()
    }
    pub fn update_sounds(&mut self, patches: &[(u8, SynthSettings)], selected: SynthSettings) {
        if let Some(Preview::Song {
            players,
            design_source,
            ..
        }) = &mut self.song
        {
            for engine in players {
                if let Some(source) = *design_source {
                    engine.update_preview_sound(source, selected);
                } else {
                    for &(id, patch) in patches {
                        engine.update_preview_sound(id, patch);
                    }
                }
            }
        }
        if let Some(Preview::Phrase(p)) = &mut self.audition {
            p.sound = selected;
            p.synth.set_oscillators(selected.oscillators);
            p.note.env = selected.env;
            p.step = selected
                .phrase
                .as_ref()
                .map_or(0, |phrase| p.step.min(phrase.steps().len() - 1));
            p.synth.set_tone(
                selected.filter,
                selected.body_resonance,
                selected.step(p.step),
            );
        }
        if let Some(Preview::Note {
            synth,
            gain,
            design_pitch: Some(pitch),
            rate,
        }) = &mut self.audition
        {
            *gain = selected.amplitude;
            synth.set_oscillators(selected.oscillators);
            synth.set_tone(selected.filter, selected.body_resonance, selected.step(0));
            synth.set_preview_envelope(selected.env);
            synth.retune_preview_note(Preview::frequency(selected, *pitch), *rate);
        }
    }
    pub fn update(&mut self, edit: &SequenceEdit) {
        if let Some(Preview::Song {
            players, region, ..
        }) = &mut self.song
        {
            for engine in players.iter_mut() {
                engine.update_sequence(edit);
            }
            if let Some(r) = region {
                r.samples = players[0].preview_samples(r.start, r.end);
            }
        }
    }
    pub fn next(&mut self) -> Option<f32> {
        self.render(&mut ())
    }
    pub fn render(&mut self, tap: &mut impl LayerTap) -> Option<f32> {
        let song = self.song.as_mut().map(|p| p.render(tap));
        let note = self
            .audition
            .as_mut()
            .filter(|n| match n {
                Preview::Note { synth, .. } => synth.is_active(),
                Preview::Phrase(p) => p.group == 0 || p.pending() || p.synth.is_active(),
                Preview::Song { .. } => false,
            })
            .map(|p| p.render(tap));
        match (song, note) {
            (Some(a), Some(b)) => Some(a + b),
            _ => song.or(note),
        }
    }
}

// The UI replaces pending edits. Audio takes only the latest changes at a buffer boundary.
// Swapped-out engines and edits stay here until the UI can dispose of them.
#[derive(Default)]
pub(crate) struct PreviewInbox {
    pub watch_tracks: Vec<u8>,
    pub playing_step: Option<usize>,
    pub beat: Option<f64>,
    replacement: Option<Option<Preview>>,
    note: Option<Preview>,
    edit: Option<SequenceEdit>,
    patches: Option<(Vec<(u8, SynthSettings)>, SynthSettings)>,
    retired: PreviewMix,
    done_edit: Option<SequenceEdit>,
    done_patches: Option<Vec<(u8, SynthSettings)>>,
}
impl PreviewInbox {
    pub fn replace(&mut self, sound: Option<Preview>) {
        if matches!(sound, Some(Preview::Note { .. } | Preview::Phrase(_))) {
            self.retired.audition = None;
            self.note = sound;
        } else {
            self.retired = PreviewMix::default();
            self.beat = sound.as_ref().and_then(Preview::beat);
            self.note = None;
            self.edit = None;
            self.patches = None;
            self.replacement = Some(sound);
        }
    }
    pub fn sounds(&mut self, patches: &[(u8, SynthSettings)], selected: SynthSettings) {
        self.done_patches = None;
        self.patches = Some((patches.to_vec(), selected));
    }
    pub fn sequence(&mut self, edit: SequenceEdit) {
        self.done_edit = None;
        self.edit = Some(edit);
    }
    pub fn apply(&mut self, mix: &mut PreviewMix) {
        if let Some(sound) = self.replacement.take() {
            self.retired = mix.replace(sound);
        }
        if let Some(note) = self.note.take() {
            let old = mix.replace(Some(note));
            if old.audition.is_some() {
                self.retired.audition = old.audition;
            }
        }
        if let Some(edit) = self.edit.take() {
            mix.update(&edit);
            self.done_edit = Some(edit);
        }
        if let Some((patches, selected)) = self.patches.take() {
            mix.update_sounds(&patches, selected);
            self.done_patches = Some(patches);
        }
        self.beat = mix.beat();
        self.playing_step = match (&mix.audition, &mix.song) {
            (Some(Preview::Phrase(p)), _) if p.synth.is_active() => Some(p.step),
            (_, Some(Preview::Song { players, .. })) => self
                .watch_tracks
                .iter()
                .find_map(|&id| players.iter().find_map(|engine| engine.phrase_step(id))),
            _ => None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looper::{LoopNoteEvent, Velocity};

    fn song() -> Song {
        let mut song = rust_synth_engine::storage::songs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../data/songs/hey_jude.json"
        ))
        .unwrap();
        song.settings.bpm = 120.;
        song.tempo_changes.clear();
        let t = &mut song.tracks[0];
        t.events.truncate(2);
        t.events[0].position_beats = 0.;
        t.events[1].position_beats = 2.;
        song
    }

    fn start(song: &Song) -> PreviewMix {
        let mut mix = PreviewMix::default();
        mix.replace(Some(
            Preview::song(
                song,
                8000,
                0.,
                &[(vec![song.tracks[0].id], InstrumentSet::default())],
                &[],
            )
            .unwrap(),
        ));
        mix
    }

    #[test]
    fn explicit_solo_and_region_loop_leave_mixer_state_unchanged() {
        let mut source = song();
        source.tracks[0].muted = true;
        source.tracks[1].solo = true;
        let solo = solo_song(&source, source.tracks[0].id).unwrap();
        let mut mix = start(&solo);
        mix.song.as_mut().unwrap().set_region(Some((0.25, 0.5)));
        let mut peak = 0_f32;
        for _ in 0..1000 {
            peak = peak.max(mix.next().unwrap().abs());
        }
        assert!(peak > 0.);
        assert!((mix.beat().unwrap() - 0.5).abs() < 0.0001);
        mix.next();
        assert!((mix.beat().unwrap() - 0.25025).abs() < 0.0001);
        assert!(source.tracks[0].muted && source.tracks[1].solo);
    }
    #[test]
    fn audition_reports_steps_and_leaves_song_running() {
        let mut mix = start(&song());
        let sound = rust_synth_engine::storage::characters::get("Nightingale")
            .unwrap()
            .instruments
            .lead
            .settings();
        let mut inbox = PreviewInbox::default();
        for selection in [Some(2), None] {
            inbox.replace(Some(Preview::phrase(
                sound,
                60,
                Velocity::default(),
                0.1,
                8000,
                selection,
            )));
            inbox.apply(&mut mix);
            let start = mix.beat().unwrap();
            let steps = if selection.is_some() {
                1
            } else {
                sound.phrase.unwrap().steps().len()
            };
            for i in 0..steps {
                assert!(mix.next().unwrap().is_finite());
                inbox.apply(&mut mix);
                assert_eq!(inbox.playing_step, Some(selection.unwrap_or(i)));
                for _ in 1..1200 {
                    mix.next();
                }
            }
            assert!(mix.beat().unwrap() > start);
            for _ in 0..24000 {
                mix.next();
            }
            inbox.apply(&mut mix);
            assert_eq!(inbox.playing_step, None);
        }
    }

    #[test]
    fn preview_inbox_applies_latest_edit_and_cancels_pending_audio_on_stop() {
        let mut song = song();
        let mut inbox = PreviewInbox::default();
        let mut mix = PreviewMix::default();
        inbox.replace(start(&song).song);
        for bpm in [90., 60.] {
            song.settings.bpm = bpm;
            inbox.sequence(SequenceEdit::new(&song).unwrap());
        }
        inbox.apply(&mut mix);
        for _ in 0..800 {
            mix.next();
        }
        assert!((mix.beat().unwrap() - 0.1).abs() < 0.0001);
        inbox.replace(start(&song).song);
        inbox.replace(None);
        inbox.apply(&mut mix);
        assert!(mix.next().is_none());
    }
    #[test]
    fn designer_auditions_muted_tracks_without_rerouting_or_restarting() {
        use crate::{envelope::Adsr, synth::VoiceMode, waveform::Waveform};
        let mut song = song();
        song.tracks[0].muted = true;
        song.tracks[1].solo = true;
        let original = song.clone();
        let id = song.tracks[0].id;
        let mut patch = song.instruments[1].kind.preset().settings;
        patch.oscillators = Waveform::Sine.into();
        patch.env = Adsr::new(0., 0., 1., 0.);
        let mut mix = PreviewMix::default();
        mix.replace(Some(
            Preview::design_track(&song, id, patch, 8000, 0.25).unwrap(),
        ));
        let peak = |mix: &mut PreviewMix| {
            (0..400)
                .map(|_| mix.next().unwrap().abs())
                .fold(0f32, f32::max)
        };
        assert!(peak(&mut mix) > 0.001);
        patch.env = Adsr::new(0., 0., 0., 0.);
        mix.update_sounds(&[], patch);
        assert_eq!(peak(&mut mix), 0.);
        patch.env = Adsr::new(0., 0., 1., 0.);
        patch.oscillators = Waveform::Triangle.into();
        patch.mode = VoiceMode::Legato;
        patch.octave_shift = 1;
        mix.update_sounds(&[], patch);
        assert!(peak(&mut mix) > 0.001);
        assert_eq!(mix.beat(), Some(0.55));
        assert!(song == original);
    }

    #[test]
    fn song_preview_follows_assignments_and_piano_keeps_its_own_sound() {
        let song = song();
        let mut mix = start(&song);
        let mut muted = song.instruments[0].kind.preset().settings;
        muted.amplitude = 0.;
        mix.update_sounds(&[(song.instruments[1].id, muted)], muted);
        assert!((0..400).any(|_| mix.next().unwrap().abs() > 0.001));
        mix.update_sounds(&[(song.tracks[0].instrument_id, muted)], muted);
        assert!((0..400).all(|_| mix.next() == Some(0.)));
        let piano = crate::presets::InstrumentKind::Piano.preset().settings;
        mix.replace(Some(Preview::design_note(
            piano,
            60,
            Velocity::default(),
            1.,
            8000,
        )));
        mix.update_sounds(&[], muted);
        assert!((0..400).all(|_| mix.next() == Some(0.)));
        mix.replace(Some(Preview::note(
            piano,
            60,
            1.,
            Velocity::default(),
            1.,
            8000,
        )));
        mix.update_sounds(&[], muted);
        assert!((0..400).any(|_| mix.next().unwrap().abs() > 0.001));
    }

    #[test]
    fn edits_preserve_phase_and_velocity_changes_do_not_retrigger() {
        let mut song = song();
        let mut mix = start(&song);
        let mut reference = start(&song);
        // The exact amplitude ratio requires velocity-neutral harmonics.
        let keys = crate::presets::InstrumentKind::Keys.preset().settings;
        for preview in [&mut mix, &mut reference] {
            preview.update_sounds(&[(song.tracks[0].instrument_id, keys)], keys);
        }
        for _ in 0..1000 {
            mix.next();
            reference.next();
        }
        song.tracks[0].events[1].position_beats = 3.;
        mix.update(&SequenceEdit::new(&song).unwrap());
        for _ in 0..200 {
            assert_eq!(mix.next(), reference.next());
        }
        let LoopNoteEvent::On { velocity, .. } = &mut song.tracks[0].events[0].event else {
            unreachable!()
        };
        *velocity = Velocity::new(64).unwrap();
        mix.update(&SequenceEdit::new(&song).unwrap());
        let mut peak = 0f32;
        for _ in 0..200 {
            let full = reference.next().unwrap();
            peak = peak.max(full.abs());
            assert!((mix.next().unwrap() - full * 64. / 127.).abs() < 0.00001);
        }
        assert!(peak > 0.001);
        assert_eq!(mix.beat(), reference.beat());
    }

    #[test]
    fn audition_and_tempo_edits_keep_the_playhead_running() {
        let mut song = song();
        let mut mix = start(&song);
        for _ in 0..1000 {
            mix.next();
        }
        mix.replace(Some(Preview::note(
            song.instruments[0].kind.preset().settings,
            60,
            1.,
            Velocity::default(),
            0.25,
            8000,
        )));
        for _ in 0..1000 {
            mix.next();
        }
        assert_eq!(mix.beat(), Some(0.5));
        song.settings.bpm = 60.;
        mix.update(&SequenceEdit::new(&song).unwrap());
        assert_eq!(mix.beat(), Some(0.5));
        for _ in 0..1000 {
            mix.next();
        }
        assert_eq!(mix.beat(), Some(0.625));
        mix.replace(None);
        assert_eq!(mix.next(), None);
    }

    #[test]
    fn future_edits_play_at_their_boundary_and_survive_loop_wrap() {
        let mut song = song();
        let events = std::mem::take(&mut song.tracks[0].events);
        let mut mix = start(&song);
        for _ in 0..2000 {
            mix.next();
        }
        song.tracks[0].events = events;
        song.tracks[0].events[0].position_beats = 1.;
        mix.update(&SequenceEdit::new(&song).unwrap());
        for _ in 0..2000 {
            assert_eq!(mix.next(), Some(0.));
        }
        assert_eq!(mix.beat(), Some(1.));
        assert!((0..500).any(|_| mix.next().unwrap().abs() > 0.001));
        for _ in 0..4000 * song.settings.beats {
            if mix.beat() == Some(0.) {
                break;
            }
            mix.next();
        }
        assert_eq!(mix.beat(), Some(0.));
        for _ in 0..4000 {
            assert_eq!(mix.next(), Some(0.));
        }
        assert!((0..500).any(|_| mix.next().unwrap().abs() > 0.001));
    }

    #[test]
    fn deleting_and_restoring_a_sounding_note_updates_a_solo_preview() {
        let mut song = song();
        let mut mix = start(&song);
        for _ in 0..500 {
            mix.next();
        }
        let events = std::mem::take(&mut song.tracks[0].events);
        mix.update(&SequenceEdit::new(&song).unwrap());
        for _ in 0..8000 {
            mix.next();
        }
        assert_eq!(mix.next(), Some(0.));
        song.tracks[0].events = events;
        song.tracks[0].events[1].position_beats = 4.;
        mix.update(&SequenceEdit::new(&song).unwrap());
        assert!((0..1000).any(|_| mix.next().unwrap().abs() > 0.001));
    }
}
