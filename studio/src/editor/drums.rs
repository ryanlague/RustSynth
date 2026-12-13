use super::*;
use crate::instrument::{DrumRange, Instrument};
use rust_synth_engine::{instrument_set::DrumKit, instrument_type::TrackRole};
#[derive(Default)]
pub(super) struct Drums {
    id: u8,
}
fn range(key: u8, kind: InstrumentKind) -> DrumRange {
    DrumRange {
        first: key,
        last: key,
        kind,
        play_pitch: match kind {
            InstrumentKind::Kick => Some(69),
            InstrumentKind::Snare => Some(108),
            _ => None,
        },
        gain: 0.7,
    }
}
pub(super) const KITS: &str = "data/drum_kits.json";

#[derive(serde::Serialize, serde::Deserialize)]
struct Kit {
    drums: DrumKit,
    mappings: Vec<DrumRange>,
}
type Kits = std::collections::BTreeMap<String, Kit>;

fn read(path: &str) -> Result<Kits, String> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Kits::new()),
        Err(e) => return Err(e.to_string()),
    };
    let kits: Kits = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    for (name, kit) in &kits {
        Instrument::drum_kit(1, name.clone(), kit.mappings.clone())?;
    }
    Ok(kits)
}

impl Drums {
    fn add_track(song: &mut Song, map: Vec<DrumRange>) -> Result<u8, String> {
        let id = (1..=255)
            .find(|id| song.instrument(*id).is_none())
            .ok_or("No free instrument IDs")?;
        let track = (1..=255)
            .find(|id| !song.tracks.iter().any(|t| t.id == *id))
            .ok_or("No free track IDs")?;
        song.instruments
            .push(Instrument::drum_kit(id, format!("Kit {id}"), map)?);
        song.tracks.push(SongTrack {
            id: track,
            instrument_id: id,
            role: Some(TrackRole::Percussion),
            requires_polyphony: false,
            assignment_priority: 0,
            input: song.inputs.as_ref().and_then(|v| v.first()).map(|i| i.id),
            muted: false,
            solo: false,
            volume: 0.8,
            events: Vec::new(),
        });
        Ok(id)
    }
    pub fn names() -> Result<Vec<String>, String> {
        Ok(read(KITS)?.into_keys().collect())
    }
    pub fn current<'a>(&self, song: &'a Song) -> Option<&'a Instrument> {
        song.instrument(self.id)
            .filter(|i| TrackRole::for_instrument(i.kind) == TrackRole::Percussion)
    }
    pub fn save(&self, draft: &Draft, path: &str, name: &str) -> Result<(), String> {
        let selected = self.current(&draft.song).ok_or("Add a drum track first")?;
        if name.is_empty() || name.len() > config::MAX_SYNTH_NAME_BYTES {
            return Err(format!(
                "Use a kit name of 1–{} bytes",
                config::MAX_SYNTH_NAME_BYTES
            ));
        }
        let mapped = Instrument::drum_kit(1, name.into(), selected.drum_map.clone())?;
        let mut kits = read(path)?;
        kits.insert(
            name.into(),
            Kit {
                drums: draft.kit,
                mappings: mapped.drum_map,
            },
        );
        crate::song::write_json_file(
            path,
            &serde_json::to_vec_pretty(&kits).map_err(|e| e.to_string())?,
        )
    }
    pub fn load(&mut self, draft: &mut Draft, path: &str, name: &str) -> Result<(), String> {
        let kit = read(path)?.remove(name).ok_or("Select a drum kit")?;
        let mut song = draft.song.clone();
        let id = if self.current(&song).is_some() {
            self.id
        } else {
            Self::add_track(&mut song, kit.mappings.clone())?
        };
        let slot = song.instruments.iter_mut().find(|i| i.id == id).unwrap();
        slot.name = name.into();
        slot.drum_map = kit.mappings;
        song.validate()?;
        if draft.settings(id).is_none() {
            draft
                .patches
                .push((id, song.instrument(id).unwrap().kind.preset().settings));
        }
        draft.song = song;
        self.id = id;
        draft.kit = kit.drums;
        Ok(())
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        song: &mut Song,
        audition: &mut DrumKit,
        action: &mut Action,
    ) -> Result<(), String> {
        let is_drum = |i: &&Instrument| TrackRole::for_instrument(i.kind) == TrackRole::Percussion;
        if !song
            .instruments
            .iter()
            .filter(is_drum)
            .any(|i| i.id == self.id)
        {
            self.id = song.instruments.iter().find(is_drum).map_or(0, |i| i.id);
        }
        let mut create = false;
        ui.horizontal_wrapped(|ui| {
            for kit in song.instruments.iter().filter(is_drum) {
                ui.selectable_value(&mut self.id, kit.id, kit.label());
            }
            create = ui.button("+ Drum track").clicked();
        });
        if create {
            let map = vec![
                range(36, InstrumentKind::Kick),
                range(38, InstrumentKind::Snare),
                range(42, InstrumentKind::HiHat),
            ];
            self.id = Self::add_track(song, map)?;
        }
        let Some(kit) = song.instruments.iter_mut().find(|i| i.id == self.id) else {
            ui.weak("Add a drum track, then draw its rhythm in Song Editor.");
            return Ok(());
        };
        ui.horizontal_wrapped(|ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut kit.name);
            ui.label("Audition kit");
            kit_picker(ui, audition);
        });
        ui.weak("Inclusive MIDI ranges trigger a drum. Fixed sets its playback pitch. The kit affects Studio previews. Band players use their own kits.");
        let mut delete = None;
        let removable = kit.drum_map.len() > 1;
        egui::ScrollArea::horizontal()
            .id_salt("drum-grid")
            .show(ui, |ui| {
                egui::Grid::new("ranges")
                    .striped(true)
                    .spacing([10., 10.])
                    .show(ui, |ui| {
                        for title in [
                            "First",
                            "Last",
                            "Component",
                            "Fixed",
                            "Pitch",
                            "Gain",
                            "Listen",
                            "",
                        ] {
                            ui.strong(title);
                        }
                        ui.end_row();
                        for (i, r) in kit.drum_map.iter_mut().enumerate() {
                            ui.push_id(i, |ui| {
                                ui.add(egui::DragValue::new(&mut r.first).range(0..=127))
                            });
                            ui.add(egui::DragValue::new(&mut r.last).range(r.first..=127));
                            egui::ComboBox::from_id_salt(("component", i))
                                .width(100.)
                                .selected_text(r.kind.preset().name)
                                .show_ui(ui, |ui| {
                                    for k in [
                                        InstrumentKind::Kick,
                                        InstrumentKind::Snare,
                                        InstrumentKind::HiHat,
                                        InstrumentKind::NoiseTom,
                                    ] {
                                        ui.selectable_value(&mut r.kind, k, k.preset().name);
                                    }
                                });
                            let mut fixed = r.play_pitch.is_some();
                            if ui.checkbox(&mut fixed, "").changed() {
                                r.play_pitch =
                                    fixed.then(|| audition.default_pitch(r.kind, r.first));
                            }
                            if let Some(p) = &mut r.play_pitch {
                                ui.add(egui::DragValue::new(p).range(0..=127));
                            } else {
                                ui.weak("Auto");
                            }
                            ui.add(egui::Slider::new(&mut r.gain, 0.0..=1.0).max_decimals(2));
                            if ui.button("▶ Hit").clicked() {
                                *action = hit(*audition, *r, r.first, Velocity::default());
                            }
                            if ui
                                .add_enabled(removable, egui::Button::new("Remove"))
                                .clicked()
                            {
                                delete = Some(i);
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some(i) = delete {
            kit.drum_map.remove(i);
        }
        if ui.button("+ Mapping").clicked() {
            let key = (36..=127)
                .chain(0..36)
                .find(|p| !kit.drum_map.iter().any(|r| (r.first..=r.last).contains(p)))
                .ok_or("All MIDI keys are mapped")?;
            kit.drum_map.push(range(key, kit.kind));
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for r in &kit.drum_map {
                for key in r.first..=r.last {
                    if ui
                        .add_sized(
                            [96., 56.],
                            egui::Button::new(format!(
                                "{}\n{}",
                                r.kind.preset().name,
                                pitch_name(key)
                            ))
                            .fill(egui::Color32::from_rgb(45, 74, 74)),
                        )
                        .clicked()
                    {
                        *action = hit(*audition, *r, key, Velocity::default());
                    }
                }
            }
        });
        Ok(())
    }
}
pub(super) fn hit(kit: DrumKit, r: DrumRange, pitch: u8, velocity: Velocity) -> Action {
    let set = InstrumentSet {
        drums: kit,
        ..Default::default()
    };
    Action::Note(
        set.sound(r.kind, TrackRole::Percussion),
        r.play_pitch
            .unwrap_or_else(|| kit.default_pitch(r.kind, pitch)),
        f64::from(r.gain) * velocity.gain(),
        0.3,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kit_load_checks_existing_notes_before_changing_the_draft() {
        let song = Song::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../data/songs/hey_jude.json"
        ))
        .unwrap();
        let mut draft = Draft {
            song,
            patches: vec![],
            kit: DrumKit::Toy,
        };
        let mut drums = Drums { id: 7 };
        let file = std::env::temp_dir().join(format!("studio-kits-{}.json", std::process::id()));
        let path = file.to_str().unwrap();
        drums.save(&draft, path, "Toy kit").unwrap();
        let mut bad = draft.clone();
        bad.song
            .instruments
            .iter_mut()
            .find(|i| i.id == 7)
            .unwrap()
            .drum_map = vec![range(36, InstrumentKind::Kick)];
        drums.save(&bad, path, "Kick only").unwrap();
        draft.kit = DrumKit::Room;
        let before = draft.clone();
        assert!(drums.load(&mut draft, path, "Kick only").is_err());
        assert!(draft == before);
        drums.load(&mut draft, path, "Toy kit").unwrap();
        assert_eq!(draft.kit, DrumKit::Toy);
        assert_eq!(draft.song.instrument(7).unwrap().name, "Toy kit");
        std::fs::remove_file(file).unwrap();
    }
}
