//! Keep separate undo stacks for each editing target. Only copy data on change.
use super::*;
use rust_synth_engine::{
    instrument_set::{KitFile, PitchedVoice},
    storage::characters::Profile,
};

#[derive(PartialEq)]
enum State {
    Song(Song, Vec<(u8, SynthSettings)>),
    Session(Vec<(u8, SynthSettings)>),
    Voice(TrackRole, Box<PitchedVoice>),
    Kit(KitFile),
    Character(Box<Profile>),
    Band(Vec<Profile>),
}
impl State {
    fn capture(e: &Editor, tab: Tab) -> Self {
        let draft = e.draft.as_ref().unwrap();
        let w = &e.workspace;
        match tab {
            Tab::Sound if w.session_sound => Self::Session(draft.patches.clone()),
            Tab::Sound => Self::Voice(
                w.role,
                e.character
                    .profile
                    .instruments
                    .pitched_voice(w.role)
                    .unwrap()
                    .into(),
            ),
            Tab::Drums if !w.song_mapping => Self::Kit(w.kit.clone().unwrap()),
            Tab::Character => Self::Character(Box::new(e.character.profile.clone())),
            Tab::Band => Self::Band(e.band.members.clone()),
            _ => Self::Song(draft.song.clone(), draft.patches.clone()),
        }
    }
    fn matches(&self, e: &Editor) -> bool {
        let draft = e.draft.as_ref().unwrap();
        match self {
            Self::Song(song, _) => song == &draft.song,
            Self::Session(p) => p == &draft.patches,
            Self::Voice(role, v) => {
                Some(**v) == e.character.profile.instruments.pitched_voice(*role)
            }
            Self::Kit(k) => Some(k) == e.workspace.kit.as_ref(),
            Self::Character(p) => p.as_ref() == &e.character.profile,
            Self::Band(b) => b == &e.band.members,
        }
    }
    fn apply(&self, e: &mut Editor) {
        let draft = e.draft.as_mut().unwrap();
        match self {
            Self::Song(song, patches) => {
                // Restore the sound of removed or retyped tracks only. Other mixer edits
                // have a separate undo history.
                for &(id, patch) in patches {
                    if song.instrument(id).map(|i| i.kind)
                        != draft.song.instrument(id).map(|i| i.kind)
                    {
                        draft.patches.retain(|(slot, _)| *slot != id);
                        draft.patches.push((id, patch));
                    }
                }
                draft.song = song.clone();
                draft.sync_patches();
                e.refresh();
            }
            Self::Session(p) => {
                draft.patches = p.clone();
                draft.sync_patches();
            }
            Self::Voice(role, v) => {
                e.workspace.role = *role;
                *e.workspace.voice(&mut e.character.profile.instruments) = **v;
            }
            Self::Kit(k) => e.workspace.kit = Some(k.clone()),
            Self::Character(p) => {
                if e.character.profile.instruments.drums != p.instruments.drums
                    && e.workspace.edited_kit().is_none()
                {
                    e.workspace.set_kit(p.instruments.drums);
                }
                e.character.profile.clone_from(p);
            }
            Self::Band(b) => e.band.set_lineup(storage::bands::Lineup {
                name: e.band.name.clone(),
                members: b.clone(),
            }),
        }
    }
}
#[derive(Default)]
struct History {
    past: Vec<State>,
    current: Option<State>,
    future: Vec<State>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum Target {
    Song,
    Mixer,
    Lead,
    Chords,
    Bass,
    Character,
    Band,
    Kit,
}

#[derive(Default)]
pub(super) struct Changes {
    stacks: std::collections::BTreeMap<Target, History>,
}
impl Changes {
    pub fn reset_song(&mut self) {
        self.stacks.remove(&Target::Song);
        self.stacks.remove(&Target::Mixer);
    }
}
impl Draft {
    pub(super) fn sync_patches(&mut self) {
        self.patches
            .retain(|(id, _)| self.song.instrument(*id).is_some());
        for i in &self.song.instruments {
            if !self.patches.iter().any(|(id, _)| *id == i.id) {
                self.patches.push((i.id, i.kind.preset().settings));
            }
        }
    }
}
impl Editor {
    pub(super) fn stack(&self, tab: Tab) -> Target {
        match tab {
            Tab::Sound if self.workspace.session_sound => Target::Mixer,
            Tab::Sound => match self.workspace.role {
                TrackRole::Lead => Target::Lead,
                TrackRole::Chordal => Target::Chords,
                _ => Target::Bass,
            },
            Tab::Character => Target::Character,
            Tab::Band => Target::Band,
            Tab::Drums if !self.workspace.song_mapping => Target::Kit,
            Tab::Drums | Tab::Song => Target::Song,
        }
    }
    pub(super) fn checkpoint(&mut self, tab: Tab) {
        if self.draft.is_none() {
            return;
        }
        let i = self.stack(tab);
        if self
            .changes
            .stacks
            .get(&i)
            .and_then(|h| h.current.as_ref())
            .is_none_or(|s| !s.matches(self))
        {
            self.changes.stacks.insert(
                i,
                History {
                    current: Some(State::capture(self, tab)),
                    ..Default::default()
                },
            );
        }
    }
    pub(super) fn available(&self, tab: Tab) -> (bool, bool) {
        let Some(h) = self.changes.stacks.get(&self.stack(tab)) else {
            return (false, false);
        };
        (!h.past.is_empty(), !h.future.is_empty())
    }
    pub(super) fn record(&mut self, tab: Tab) -> bool {
        let i = self.stack(tab);
        if self
            .changes
            .stacks
            .get(&i)
            .and_then(|h| h.current.as_ref())
            .is_some_and(|s| s.matches(self))
        {
            return false;
        }
        let state = State::capture(self, tab);
        let h = self.changes.stacks.entry(i).or_default();
        let Some(previous) = h.current.replace(state) else {
            return false;
        };
        if !self.dragging {
            if h.past.len() >= 24 {
                h.past.remove(0);
            }
            h.past.push(previous);
        }
        h.future.clear();
        if matches!(i, Target::Band | Target::Song) {
            self.band.reset();
        }
        self.changed();
        true
    }
    pub(super) fn changed(&mut self) {
        self.dirty = self.baseline != self.draft;
        self.song_unsaved = self
            .draft
            .as_ref()
            .is_some_and(|d| Some(&d.song) != self.saved_song.as_ref());
        self.recovery.schedule();
        self.error.clear();
        self.message.clear();
    }
    pub(super) fn restore(&mut self, tab: Tab, undo: bool) {
        let i = self.stack(tab);
        let h = self.changes.stacks.entry(i).or_default();
        let (from, to) = if undo {
            (&mut h.past, &mut h.future)
        } else {
            (&mut h.future, &mut h.past)
        };
        if let Some(state) = from.pop() {
            to.push(h.current.take().unwrap());
            state.apply(self);
            self.changes.stacks.entry(i).or_default().current = Some(state);
            self.changed();
        }
    }
}

#[test]
fn undo_isolated_by_role_and_song_save_is_independent_of_mixer() {
    let mut editor = Editor::default();
    editor.open(tracks::blank(44100), &[], None).unwrap();
    let original = editor.instruments();
    editor.enter(Tab::Sound);
    let patch = original.sound(InstrumentKind::LeadVoice, TrackRole::Lead);
    editor.character.profile.instruments.lead.patch = Some(SynthSettings {
        amplitude: 0.132,
        ..patch
    });
    assert!(editor.record(Tab::Sound));
    let lead = editor.instruments().lead;
    editor.workspace.role = TrackRole::Bass;
    editor.enter(Tab::Sound);
    editor.character.profile.instruments.bass.patch = Some(patch);
    assert!(editor.record(Tab::Sound));
    assert!(!editor.dirty);
    editor.enter(Tab::Song);
    editor.draft.as_mut().unwrap().song.settings.bpm = 99.;
    assert!(editor.record(Tab::Song));
    assert!(editor.song_changed() && editor.dirty);
    editor.mark_song_saved();
    assert!(!editor.song_changed() && editor.dirty);
    editor.restore(Tab::Sound, true);
    assert_eq!(editor.instruments().bass, original.bass);
    assert_eq!(editor.instruments().lead, lead);
    assert!(!editor.song_changed());
    editor.restore(Tab::Song, true);
    assert!(editor.song_changed() && !editor.dirty);
    editor.restore(Tab::Song, false);
    assert!(!editor.song_changed() && editor.dirty);
    editor.enter(Tab::Band);
    assert_ne!(editor.band.selected().instruments.lead, lead);
}
