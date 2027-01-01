//! Prepared on the UI thread. The device callback only advances the voices.
use super::AudiblePlayers;
use crate::{
    config,
    live_engine::{LiveEngine, SequenceEdit, SynthSettings},
    looper::Velocity,
    song::Song,
    synth::Synth,
    synth_event::SynthEvent,
};
use engine::{instrument_set::InstrumentSet, note::Note, oscillator::LayerTap};

pub(crate) struct Region {
    start: f64,
    end: f64,
    samples: std::ops::Range<usize>,
}

/// A fixed reference, a single editable step or a complete phrase.
enum AuditionMode {
    Reference,
    Step(usize),
    Phrase,
}

pub(crate) struct Audition {
    synth: Synth,
    sound: SynthSettings,
    note: Note,
    pitch: u8,
    rate: u32,
    mode: AuditionMode,
    group: usize,
    remaining: usize,
}

impl Audition {
    fn step(&self) -> usize {
        let Some(phrase) = &self.sound.phrase else {
            return 0;
        };
        match self.mode {
            AuditionMode::Reference => 0,
            AuditionMode::Step(index) => index.min(phrase.steps().len() - 1),
            AuditionMode::Phrase => phrase.index(0, self.group),
        }
    }

    fn has_next(&self) -> bool {
        matches!(self.mode, AuditionMode::Phrase)
            && self
                .sound
                .phrase
                .as_ref()
                .is_some_and(|p| self.group + 1 < p.cycle_len())
    }

    fn set_tone(&mut self) {
        self.synth.set_tone(
            self.sound.filter,
            self.sound.body_resonance,
            self.sound.step(self.step()),
        );
    }

    fn update(&mut self, sound: SynthSettings) {
        if matches!(self.mode, AuditionMode::Reference) {
            return;
        }
        self.sound = sound;
        self.note.frequency = Note::frequency_for_pitch(self.pitch, sound.octave_shift);
        self.note.env = sound.env;
        self.synth.set_oscillators(sound.oscillators);
        self.set_tone();
        self.synth.set_preview_envelope(sound.env);
        self.synth
            .retune_preview_note(self.note.frequency, self.rate);
    }

    fn strike(&mut self) {
        self.set_tone();
        self.synth
            .play_note(&self.note, config::LIVE_GLOBAL_AMPLITUDE, self.rate);
        const GAP_SEC: f64 = 0.05;
        self.remaining =
            ((self.note.duration_sec + GAP_SEC) * f64::from(self.rate)).round() as usize;
    }

    fn render(&mut self, tap: &mut impl LayerTap) -> f32 {
        if self.remaining == 0 && self.has_next() {
            self.group += 1;
            self.strike();
        }
        self.remaining = self.remaining.saturating_sub(1);
        tap.source(0, self.sound.amplitude);
        (self.synth.next_sample_with_layers(self.rate, tap) * self.sound.amplitude) as f32
    }
}

pub(crate) struct PreviewPlayer {
    index: usize,
    engine: LiveEngine,
    gain: f32,
    target: f32,
}

impl PreviewPlayer {
    fn new(index: usize, engine: LiveEngine) -> Self {
        Self {
            index,
            engine,
            gain: 1.,
            target: 1.,
        }
    }
}

pub(crate) enum Preview {
    Audition(Box<Audition>),
    Song {
        rate: u32,
        players: Vec<PreviewPlayer>,
        design_source: Option<u8>,
        region: Option<Region>,
    },
}

pub(super) fn solo_song(song: &Song, id: u8) -> Result<Song, String> {
    let mut solo = song.clone();
    solo.click_solo = false;
    solo.tracks.retain(|t| t.id == id);
    let track = solo.tracks.first_mut().ok_or("Select a track")?;
    track.muted = false;
    track.solo = false;
    Ok(solo)
}
#[derive(Default)]
pub(super) struct Edits<'a> {
    pub player: Option<usize>,
    pub patches: &'a [(u8, SynthSettings)],
    pub kit: Option<&'a engine::instrument_set::KitFile>,
}

impl Preview {
    pub fn design(
        sound: SynthSettings,
        pitch: u8,
        velocity: Velocity,
        duration: f64,
        rate: u32,
        selected: Option<usize>,
    ) -> Self {
        let mode = selected.map_or(AuditionMode::Phrase, AuditionMode::Step);
        Self::audition(sound, pitch, 1., velocity, duration, rate, mode)
    }

    pub fn note(
        sound: SynthSettings,
        pitch: u8,
        gain: f64,
        velocity: Velocity,
        duration: f64,
        rate: u32,
    ) -> Self {
        Self::audition(
            sound,
            pitch,
            gain,
            velocity,
            duration,
            rate,
            AuditionMode::Reference,
        )
    }

    fn audition(
        sound: SynthSettings,
        pitch: u8,
        gain: f64,
        velocity: Velocity,
        duration: f64,
        rate: u32,
        mode: AuditionMode,
    ) -> Self {
        // One reusable voice. Auditions never need a stack of held keys.
        let mut audition = Box::new(Audition {
            synth: Synth::new(1, sound.oscillators, crate::synth::VoiceMode::Polyphonic),
            sound,
            pitch,
            rate,
            mode,
            remaining: 0,
            group: 0,
            note: Note {
                frequency: Note::frequency_for_pitch(pitch, sound.octave_shift),
                start_sec: 0.,
                duration_sec: duration,
                amplitude: gain,
                velocity,
                env: sound.env,
            },
        });
        audition.strike();
        Self::Audition(audition)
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
        Self::arrangement(
            song,
            rate,
            beat,
            parts,
            Edits {
                patches,
                ..Default::default()
            },
        )
    }
    pub(super) fn arrangement(
        song: &Song,
        rate: u32,
        beat: f64,
        parts: &[(Vec<u8>, InstrumentSet)],
        edits: Edits<'_>,
    ) -> Result<Self, String> {
        song.validate()?;
        if parts.is_empty() {
            return Err("Select at least one player".into());
        }
        let mut players = Vec::with_capacity(parts.len());
        let enabled: Vec<_> = song.enabled_tracks().map(|track| track.id).collect();
        for (index, (ids, set)) in parts.iter().enumerate() {
            let audible: Vec<_> = ids
                .iter()
                .copied()
                .filter(|id| enabled.contains(id))
                .collect();
            if audible.is_empty() {
                continue;
            }
            let mut engine = song.prepare_playback(&audible, rate, *set)?;
            engine.handle(SynthEvent::SetClick(false));
            engine.handle(SynthEvent::SoloClick(false));
            if edits.player.is_none_or(|i| i == index) {
                for &(id, settings) in edits.patches {
                    engine.edit_synth(id, settings);
                }
                if let Some(kit) = edits.kit {
                    engine.apply_preview_kit(song, kit)?;
                }
            }
            engine.start_at_beat(beat);
            players.push(PreviewPlayer::new(index, *engine));
        }
        if players.is_empty() {
            // Muting the last part must silence the old mix without freezing the clock.
            let mut clock = song.prepare_studio(
                Some(&[]),
                rate,
                crate::live_engine::LoopMonitor::default(),
                None,
            )?;
            clock.handle(SynthEvent::SetClick(false));
            clock.start_at_beat(beat);
            players.push(PreviewPlayer::new(0, *clock));
        }
        Ok(Self::Song {
            rate,
            players,
            design_source: None,
            region: None,
        })
    }

    pub(super) fn set_audible_players(&mut self, audible: AudiblePlayers, fade: bool) {
        if let Self::Song { players, .. } = self {
            for player in players {
                player.target = if audible[player.index] { 1. } else { 0. };
                if !fade {
                    player.gain = player.target;
                }
            }
        }
    }

    fn seek(&mut self, beat: f64) {
        if let Self::Song { players, .. } = self {
            for player in players {
                player.engine.seek_preview_beat(beat);
            }
        }
    }

    pub fn set_region(&mut self, range: Option<(f64, f64)>) {
        if let Self::Song {
            players, region, ..
        } = self
        {
            *region = range.map(|(start, end)| Region {
                start,
                end,
                samples: players[0].engine.preview_samples(start, end),
            });
        }
    }

    pub fn beat(&self) -> Option<f64> {
        match self {
            Self::Song { players, .. } => players.first().map(|p| p.engine.playback_beat()),
            Self::Audition(_) => None,
        }
    }

    pub fn next(&mut self) -> f32 {
        self.render(&mut ())
    }

    fn render(&mut self, tap: &mut impl LayerTap) -> f32 {
        match self {
            Self::Audition(p) => p.render(tap),
            Self::Song {
                players,
                region,
                rate,
                ..
            } => players
                .iter_mut()
                .map(|player| {
                    let engine = &mut player.engine;
                    if let Some(r) = region.as_ref()
                        && !r.samples.contains(&engine.preview_position())
                    {
                        engine.seek_preview(r.samples.start);
                    }
                    let mut stereo = [0.0; 2];
                    // Advance muted players too so held notes and WAVs stay sample-aligned.
                    if player.target == 0. {
                        engine.next_frame(&mut stereo);
                    } else {
                        engine.next_frame_with_layers(&mut stereo, tap);
                    }
                    if player.gain != player.target {
                        let step = 100. / *rate as f32; // 10 ms to avoid a click.
                        player.gain += (player.target - player.gain).clamp(-step, step);
                    }
                    stereo[0] * player.gain
                })
                .sum(),
        }
    }
}

/// Auditioning a key must not replace or pause the running sequence.
#[derive(Default)]
pub(crate) struct PreviewMix {
    fade: crate::monitor::Fade<Preview>,
    song: Option<Preview>,
    audition: Option<Preview>,
}
impl PreviewMix {
    // Return displaced audio so the UI can drop it after releasing the renderer lock.
    pub fn replace(&mut self, sound: Option<Preview>) -> Self {
        match sound {
            Some(Preview::Audition(_)) => Self {
                audition: std::mem::replace(&mut self.audition, sound),
                song: None,
                fade: Default::default(),
            },
            _ => std::mem::replace(
                self,
                Self {
                    song: sound,
                    fade: Default::default(),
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
            for player in players {
                let engine = &mut player.engine;
                if let Some(source) = *design_source {
                    engine.update_preview_sound(source, selected);
                } else {
                    for &(id, patch) in patches {
                        engine.update_preview_sound(id, patch);
                    }
                }
            }
        }
        if let Some(Preview::Audition(audition)) = &mut self.audition {
            audition.update(selected);
        }
    }
    pub fn update(&mut self, edit: &SequenceEdit) {
        if let Some(Preview::Song {
            players, region, ..
        }) = &mut self.song
        {
            for player in players.iter_mut() {
                player.engine.update_sequence(edit);
            }
            if let Some(r) = region {
                r.samples = players[0].engine.preview_samples(r.start, r.end);
            }
        }
    }
    pub fn next(&mut self) -> Option<f32> {
        self.render(&mut ())
    }
    pub fn render(&mut self, tap: &mut impl LayerTap) -> Option<f32> {
        let song = self
            .song
            .as_mut()
            .map(|p| self.fade.blend(p.render(tap), Preview::next));
        let note = self
            .audition
            .as_mut()
            .filter(|n| matches!(n,Preview::Audition(p) if p.has_next()||p.synth.is_active()))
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
    pub limiting: bool,
    pub keyboard: crate::monitor::KeyboardInbox,
    pub watch_tracks: Vec<u8>,
    pub playing_step: Option<usize>,
    pub beat: Option<f64>,
    replacement: Option<Replacement>,
    pending_mix: Option<AudiblePlayers>,
    resume_mixer: Option<f64>,
    note: Option<Preview>,
    edit: Option<SequenceEdit>,
    patches: Option<(Vec<(u8, SynthSettings)>, SynthSettings)>,
    retired: PreviewMix,
    done_edit: Option<SequenceEdit>,
    done_patches: Option<Vec<(u8, SynthSettings)>>,
}
enum Replacement {
    Start(Preview),
    Refresh(Preview),
    Stop,
}

impl PreviewInbox {
    pub fn set_audible_players(&mut self, players: AudiblePlayers) {
        self.pending_mix = Some(players);
    }

    pub fn refresh(&mut self, mut sound: Preview) {
        let Some(beat) = self.beat else { return };
        // An explicit start queued in this same buffer still owns its starting beat.
        if matches!(self.replacement, Some(Replacement::Start(_))) {
            sound.seek(beat);
            self.replace(Some(sound));
            return;
        }
        self.retired = PreviewMix::default();
        self.edit = None;
        self.patches = None;
        self.pending_mix = None;
        self.replacement = Some(Replacement::Refresh(sound));
    }

    pub fn replace(&mut self, sound: Option<Preview>) {
        if matches!(sound, Some(Preview::Audition(_))) {
            self.retired.audition = None;
            self.note = sound;
        } else {
            self.retired = PreviewMix::default();
            self.pending_mix = None;
            self.resume_mixer = None;
            self.beat = sound.as_ref().and_then(Preview::beat);
            self.note = None;
            self.edit = None;
            self.patches = None;
            self.replacement = Some(sound.map_or(Replacement::Stop, Replacement::Start));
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
    pub fn return_to_mixer(&mut self) {
        if let Some(beat) = self.beat {
            self.replace(None);
            self.resume_mixer = Some(beat);
        }
    }

    // Sample the outgoing clock at the buffer boundary. Preparing the incoming
    // session on the UI thread can otherwise cost several buffers of playback.
    pub fn apply_transport(&mut self, mix: &mut PreviewMix, engine: &mut LiveEngine) {
        if let Some(beat) = self.resume_mixer.take() {
            engine.start_at_beat(mix.beat().unwrap_or(beat));
        } else if engine.is_playing()
            && let Some(Replacement::Start(sound)) = &mut self.replacement
        {
            sound.seek(engine.playback_beat());
            engine.handle(SynthEvent::StopLoop);
        }
        self.apply(mix);
    }

    fn apply(&mut self, mix: &mut PreviewMix) {
        if let Some(replacement) = self.replacement.take() {
            match replacement {
                Replacement::Start(sound) => self.retired = mix.replace(Some(sound)),
                Replacement::Stop => self.retired = mix.replace(None),
                Replacement::Refresh(mut sound) => {
                    // The old players kept rendering while the UI built the new ones.
                    // Read their beat here so edits never rewind by a callback buffer.
                    if let Some(beat) = mix.beat() {
                        sound.seek(beat);
                    }
                    let Preview::Song { rate, .. } = &sound else {
                        unreachable!()
                    };
                    let rate = *rate;
                    self.retired.song = mix.fade.begin(mix.song.replace(sound), rate);
                }
            }
        }
        if let Some(audible) = self.pending_mix.take()
            && let Some(song) = &mut mix.song
        {
            song.set_audible_players(audible, true);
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
            (Some(Preview::Audition(p)), _) if p.sound.phrase.is_some() && p.synth.is_active() => {
                Some(p.step())
            }
            (_, Some(Preview::Song { players, .. })) => self
                .watch_tracks
                .iter()
                .find_map(|&id| players.iter().find_map(|p| p.engine.phrase_step(id))),
            _ => None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looper::{LoopNoteEvent, Velocity};

    fn song() -> Song {
        let mut song = engine::storage::songs::read(concat!(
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
    fn a_draft_patch_only_changes_the_selected_member_even_when_both_play_the_same_track() {
        let song = song();
        let track = &song.tracks[0];
        let part = (vec![track.id], InstrumentSet::default());
        let mut mute = song.instruments[0].kind.preset().settings;
        mute.amplitude = 0.;
        let mut preview = Preview::arrangement(
            &song,
            8000,
            0.,
            &[part.clone(), part],
            Edits {
                player: Some(1),
                patches: &[(track.instrument_id, mute)],
                kit: None,
            },
        )
        .unwrap();
        let Preview::Song { players, .. } = &mut preview else {
            unreachable!()
        };
        let mut audible = [false; 2];
        for (player, heard) in players.iter_mut().zip(&mut audible) {
            let mut stereo = [0.; 2];
            *heard = (0..400).any(|_| {
                player.engine.next_frame_with_layers(&mut stereo, &mut ());
                stereo[0].abs() > 0.001
            });
        }
        assert_eq!(audible, [true, false]);
    }

    #[test]
    fn mixer_and_editor_exchange_the_render_beat_across_a_tempo_change() {
        let mut song = song();
        song.tempo_changes.push(engine::tempo::TempoChange {
            position_beats: 1.,
            bpm: 90.,
        });
        let mut engine = song
            .prepare_studio(None, 8000, Default::default(), None)
            .unwrap();
        let mut mix = PreviewMix::default();
        let mut inbox = PreviewInbox::default();
        engine.start_at_beat(0.95);
        inbox.replace(start(&song).song);
        for _ in 0..100 {
            engine.next_frame(&mut [0.; 2]);
        }
        let beat = engine.playback_beat();
        inbox.apply_transport(&mut mix, &mut engine);
        assert!(!engine.is_playing());
        assert!((beat - mix.beat().unwrap()).abs() < 0.0003);
        for _ in 0..500 {
            mix.next();
        }
        inbox.return_to_mixer();
        for _ in 0..100 {
            mix.next();
        }
        let beat = mix.beat().unwrap();
        assert!(beat > 1.);
        inbox.apply_transport(&mut mix, &mut engine);
        assert!(mix.beat().is_none());
        assert!(engine.is_playing());
        assert!((beat - engine.playback_beat()).abs() < 0.0003);
    }

    #[test]
    fn changing_audible_players_preserves_each_players_samples_even_through_silence() {
        let song = engine::storage::songs::get("twinkle").unwrap();
        let parts = [
            (vec![1], InstrumentSet::default()),
            (vec![2], InstrumentSet::default()),
        ];
        let build = |parts: &[(Vec<u8>, InstrumentSet)]| {
            let mut preview = Preview::song(&song, 8000, 0.25, parts, &[]).unwrap();
            preview.set_region(Some((0.25, 0.75)));
            preview
        };
        let mut voice = build(&parts[..1]);
        let mut piano = build(&parts[1..]);
        let mut inbox = PreviewInbox::default();
        let mut mix = PreviewMix::default();
        inbox.replace(Some(build(&parts)));
        for (vocal, keys) in [
            (true, true),
            (true, false),
            (false, false),
            (false, true),
            (true, true),
        ] {
            let mut audible = AudiblePlayers::default();
            audible[0] = vocal;
            audible[1] = keys;
            inbox.set_audible_players(audible);
            inbox.apply(&mut mix);
            assert_eq!(mix.beat(), voice.beat());
            for frame in 0..900 {
                let a = voice.next();
                let b = piano.next();
                let actual = mix.next().unwrap();
                if frame > 80 {
                    let expected = (if vocal { a } else { 0. }) + (if keys { b } else { 0. });
                    assert!(
                        (actual - expected).abs() < 1e-6,
                        "audible {audible:?}, frame {frame}"
                    );
                }
            }
        }
    }

    #[test]
    fn refreshing_players_uses_the_render_beat_and_preserves_region_and_stop() {
        let song = song();
        let mut inbox = PreviewInbox::default();
        let mut mix = PreviewMix::default();
        let part = (vec![song.tracks[0].id], InstrumentSet::default());
        let build = |count, beat| {
            let mut preview =
                Preview::song(&song, 8000, beat, &vec![part.clone(); count], &[]).unwrap();
            preview.set_region(Some((0.25, 0.5)));
            preview
        };
        inbox.replace(Some(build(1, 0.25)));
        inbox.refresh(build(1, 0.));
        inbox.apply(&mut mix);
        assert_eq!(mix.beat(), Some(0.25));
        inbox.refresh(build(1, 0.));
        inbox.refresh(build(2, 0.));
        for _ in 0..500 {
            mix.next();
        }
        assert_eq!(inbox.beat, Some(0.25));
        inbox.apply(&mut mix);
        assert_eq!(mix.beat(), Some(0.375));
        let Some(Preview::Song { players, .. }) = &mix.song else {
            panic!()
        };
        assert_eq!(players.len(), 2);
        assert!(players.iter().all(|p| p.engine.playback_beat() == 0.375));
        let peak = (0..501)
            .map(|_| mix.next().unwrap().abs())
            .fold(0f32, f32::max);
        assert!(peak > 0.001);
        assert_eq!(mix.beat(), Some(0.25025));
        inbox.refresh(build(1, 0.));
        inbox.replace(None);
        inbox.refresh(build(1, 0.));
        inbox.apply(&mut mix);
        assert!(mix.next().is_none());
    }

    #[test]
    fn muting_the_last_track_keeps_time_in_silence() {
        let mut song = song();
        for track in &mut song.tracks {
            track.muted = true;
        }
        let mut mix = start(&song);
        for _ in 0..1000 {
            assert_eq!(mix.next(), Some(0.));
        }
        assert_eq!(mix.beat(), Some(0.25));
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
    fn phrase_audition_retunes_the_next_syllable_after_an_octave_edit() {
        let mut sound = engine::storage::sounds::get("Choir chords")
            .unwrap()
            .settings;
        let mut mix = PreviewMix::default();
        mix.replace(Some(Preview::design(
            sound,
            69,
            Velocity::default(),
            0.1,
            48000,
            None,
        )));
        mix.next();
        sound.octave_shift = 1;
        mix.update_sounds(&[], sound);
        for _ in 0..7200 {
            mix.next();
        }
        let Some(Preview::Audition(a)) = mix.audition else {
            panic!("missing audition")
        };
        assert_eq!(a.step(), 1);
        assert_eq!(a.note.frequency, 880.);
    }

    #[test]
    fn audition_reports_steps_and_leaves_song_running() {
        let mut mix = start(&song());
        let sound = engine::storage::characters::get("Nightingale")
            .unwrap()
            .instruments
            .lead
            .settings();
        let mut inbox = PreviewInbox::default();
        for selection in [Some(2), None] {
            inbox.replace(Some(Preview::design(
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
        mix.replace(Some(Preview::design(
            piano,
            60,
            Velocity::default(),
            1.,
            8000,
            Some(0),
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
