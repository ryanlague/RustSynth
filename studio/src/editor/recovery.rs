//! One local recovery snapshot, separate from published songs and libraries.
use super::*;
use rust_synth_engine::instrument_set::KitFile;
use std::{
    path::Path,
    time::{Duration, Instant},
};
use storage::{bands::Lineup, characters::Profile};

const PATH: &str = ".studio/recovery.json";
#[derive(serde::Serialize, serde::Deserialize)]
struct Snapshot {
    draft: Draft,
    mixer_defaults: Vec<(u8, InstrumentKind, SynthSettings)>,
    profile: Profile,
    kit: Option<KitFile>,
    band: Lineup,
}
impl Snapshot {
    fn read(path: &str) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut s: Self =
            serde_json::from_reader(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
        s.draft.song.validate()?;
        s.draft.separate_tracks()?;
        s.profile.validate()?;
        s.kit.as_ref().ok_or("Missing character kit")?.validate()?;
        if !(1..=8).contains(&s.band.members.len()) {
            return Err("Invalid band size".into());
        }
        for member in &s.band.members {
            member.validate()?;
        }
        for (_, patch) in &s.draft.patches {
            patch.validate()?;
        }
        Ok(s)
    }
}
#[derive(Default)]
pub(super) struct Recovery {
    enabled: bool,
    pending: Option<Instant>,
    offer: bool,
    saved: bool,
    recovered: bool,
}
impl Recovery {
    pub fn schedule(&mut self) {
        if self.enabled {
            self.pending.get_or_insert_with(Instant::now);
            self.saved = false;
        }
    }
}
impl Editor {
    pub fn enable_recovery(&mut self) {
        self.recovery.enabled = true;
        self.recovery.offer = Path::new(PATH).exists();
    }
    pub fn take_recovered(&mut self) -> bool {
        std::mem::take(&mut self.recovery.recovered)
    }
    pub fn flush_recovery(&mut self) {
        self.write_recovery(PATH);
    }
    fn write_recovery(&mut self, path: &str) {
        if self.recovery.offer || self.recovery.pending.is_none() {
            return;
        }
        let Some(draft) = &self.draft else {
            return;
        };
        let snapshot = Snapshot {
            draft: draft.clone(),
            mixer_defaults: self.mixer_defaults.clone(),
            profile: self.character.profile.clone(),
            kit: self.workspace.kit.clone(),
            band: Lineup {
                name: self.band.name.clone(),
                members: self.band.members.clone(),
            },
        };
        match draft
            .song
            .validate()
            .and_then(|_| storage::write_json(path, &snapshot))
        {
            Ok(()) => {
                self.recovery.pending = None;
                self.recovery.saved = true;
            }
            Err(e) => {
                self.error = format!("Autosave failed · {e}");
                self.recovery.pending = Some(Instant::now());
            }
        }
    }
    pub(super) fn recovery_ui(
        &mut self,
        ui: &mut egui::Ui,
        output: Option<&AudioOutput>,
        tab: Tab,
        rate: u32,
    ) {
        if self.recovery.offer {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(GOLD, "Previous Studio draft available");
                for (path, label) in [
                    (PATH, "Recover draft"),
                    (".studio/recovery.json.bak", "Recover backup"),
                ] {
                    if Path::new(path).exists() && ui.button(label).clicked() {
                        match Snapshot::read(path) {
                            Ok(mut s) => {
                                s.draft.sync_patches();
                                self.draft = Some(s.draft);
                                self.mixer_defaults = s.mixer_defaults;
                                self.band.set_lineup(s.band);
                                self.character.profile = s.profile;
                                self.workspace.set_kit(self.instruments().drums);
                                self.workspace.kit = s.kit;
                                self.recovery.recovered = true;
                                self.saved_song = None;
                                self.validation = None;
                                self.start = 0.;
                                self.loop_end = None;
                                self.designer
                                    .focus(&self.draft.as_ref().unwrap().song, None);
                                self.changes = Default::default();
                                self.refresh();
                                self.checkpoint(Tab::Song);
                                self.checkpoint(tab);
                                self.changed();
                                self.follow_song_change(tab == Tab::Band, output, rate);
                                self.recovery.offer = false;
                            }
                            Err(e) => self.error = format!("Recovery failed · {e}"),
                        }
                    }
                }
                if ui.button("Start fresh").clicked() {
                    self.recovery.offer = false;
                }
            });
        } else if self
            .recovery
            .pending
            .is_some_and(|t| t.elapsed() >= Duration::from_secs(2))
            && !self.dragging
        {
            self.flush_recovery();
        }
    }
    pub(super) fn autosaved(&self) -> bool {
        self.recovery.saved
    }
}

#[test]
fn recovery_round_trip_and_previous_version() {
    let mut editor = Editor::default();
    editor.open(tracks::blank(44100), &[], None).unwrap();
    let path = std::env::temp_dir().join(format!("studio-recovery-{}.json", std::process::id()));
    let path = path.to_str().unwrap();
    editor.recovery.enabled = true;
    for bpm in [95., 110.] {
        editor.draft.as_mut().unwrap().song.settings.bpm = bpm;
        editor.changed();
        editor.write_recovery(path);
        assert!(editor.autosaved(), "{}", editor.error);
    }
    let saved = Snapshot::read(path).unwrap();
    assert_eq!(saved.profile, editor.character.profile);
    assert_eq!(saved.draft.song.settings.bpm, 110.);
    let bak = format!("{path}.bak");
    assert_eq!(Snapshot::read(&bak).unwrap().draft.song.settings.bpm, 95.);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(bak).unwrap();
}
