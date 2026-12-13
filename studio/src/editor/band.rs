use super::*;

use figurine::{
    assignment::{Assignment, AssignmentTrack},
    profiles::{self, Profile},
};
pub(super) const BANDS: &str = "data/bands.json";
type Lineups = std::collections::BTreeMap<String, Vec<Profile>>;

fn read_lineups(path: &str) -> Result<Lineups, String> {
    let bytes = match std::fs::read(path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Lineups::new()),
        Err(e) => return Err(e.to_string()),
    };
    let lineups: Lineups = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    for (name, members) in &lineups {
        if !(1..=8).contains(&members.len()) {
            return Err(format!("{name} needs 1–8 players"));
        }
        for member in members {
            let set = member.instruments;
            for patch in [set.lead, set.chordal, set.bass]
                .into_iter()
                .filter_map(|v| v.patch)
            {
                patch.validate()?;
            }
        }
    }
    Ok(lineups)
}

pub(super) struct Band {
    pub name: String,
    catalog: Vec<Profile>,
    members: Vec<Profile>,
    parts: Vec<Assignment>,
    selected: usize,
}
impl Default for Band {
    fn default() -> Self {
        let catalog = profiles::builtins();
        let members = vec![catalog.iter().find(|p| p.name == "Linnet").unwrap().clone()];
        Self {
            name: String::new(),
            catalog,
            members,
            selected: 0,
            parts: vec![],
        }
    }
}
impl Band {
    pub fn refresh(&mut self) -> Result<(), String> {
        let profiles = profiles::load(profiles::PATH)?;
        self.catalog = profiles::builtins();
        self.catalog.extend(profiles);
        Ok(())
    }
    pub fn reset(&mut self) {
        self.parts.clear();
    }
    fn distribute(&mut self, song: &Song) -> Result<(), String> {
        let tracks = AssignmentTrack::from_song(song)?;
        let members: Vec<_> = self
            .members
            .iter()
            .enumerate()
            .map(|(i, m)| ((i + 1) as u8, m.family))
            .collect();
        self.parts = Assignment::distribute(&tracks, &members)?;
        Ok(())
    }
    pub fn selected(&self) -> &Profile {
        &self.members[self.selected]
    }
    pub fn player_number(&self) -> usize {
        self.selected + 1
    }
    pub fn apply(&mut self, profile: Profile) {
        self.members[self.selected] = profile;
        self.reset();
    }
    pub fn character_names(&mut self) -> Result<Vec<String>, String> {
        self.refresh()?;
        Ok(self.catalog.iter().map(|p| p.name.clone()).collect())
    }
    pub fn character(&self, name: &str) -> Result<Profile, String> {
        self.catalog
            .iter()
            .find(|p| p.name == name)
            .cloned()
            .ok_or("Select a character".into())
    }
    pub fn lineup_names() -> Result<Vec<String>, String> {
        Ok(read_lineups(BANDS)?.into_keys().collect())
    }
    pub fn save(&mut self, path: &str, name: &str) -> Result<(), String> {
        if name.is_empty() || name.len() > 64 {
            return Err("Use a band name of 1–64 bytes".into());
        }
        let mut bands = read_lineups(path)?;
        bands.insert(name.into(), self.members.clone());
        crate::song::write_json_file(
            path,
            &serde_json::to_vec_pretty(&bands).map_err(|e| e.to_string())?,
        )?;
        self.name = name.into();
        Ok(())
    }
    pub fn load(&mut self, path: &str, name: &str) -> Result<(), String> {
        self.members = read_lineups(path)?.remove(name).ok_or("Select a band")?;
        self.name = name.into();
        self.selected = 0;
        self.reset();
        Ok(())
    }
    pub fn players(&self, solo: Option<usize>) -> Vec<(Vec<u8>, InstrumentSet)> {
        self.parts
            .iter()
            .filter_map(|part| {
                let i = usize::from(part.player_id - 1);
                if solo.is_some_and(|id| id != i) {
                    return None;
                }
                Some((part.track_ids.clone(), self.members[i].instruments))
            })
            .collect()
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        song: &Song,
        action: &mut Action,
    ) -> Result<(), String> {
        let playable = !song.tracks.is_empty();
        if !playable {
            ui.weak("Load a song in Song Editor to hear the band.");
        }
        let before = self.members.clone();
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.members.len() < 8, egui::Button::new("+ Player"))
                .clicked()
            {
                self.members.push(self.members[self.selected].clone());
                self.selected = self.members.len() - 1;
                self.reset();
            }
            if ui
                .add_enabled(playable, egui::Button::new("Redistribute"))
                .clicked()
            {
                *action = Action::Stop;
                self.reset();
            }
            if ui
                .add_enabled(playable, egui::Button::new("▶ Play band"))
                .clicked()
            {
                *action = Action::Band(None);
            }
            ui.weak(format!("{} / 8 players", self.members.len()));
        });
        if playable && self.parts.is_empty() {
            self.distribute(song)?;
        }
        ui.add_space(6.);
        let removable = self.members.len() > 1;
        for (i, m) in self.members.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                let tracks = self
                    .parts
                    .iter()
                    .find(|p| p.player_id as usize == i + 1)
                    .map_or(&[][..], |p| p.track_ids.as_slice());
                egui::Frame::group(ui.style())
                    .fill(if i == self.selected {
                        egui::Color32::from_rgb(29, 53, 55)
                    } else {
                        egui::Color32::from_gray(33)
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .selectable_label(self.selected == i, format!("Player {}", i + 1))
                                .clicked()
                            {
                                self.selected = i;
                            }
                            egui::ComboBox::from_id_salt("character")
                                .selected_text(&m.name)
                                .show_ui(ui, |ui| {
                                    for p in &self.catalog {
                                        if ui.selectable_label(p == m, &p.name).clicked() {
                                            *m = p.clone();
                                            self.selected = i;
                                        }
                                    }
                                });
                            ui.weak(m.family.name());
                            if ui
                                .add_enabled(playable, egui::Button::new("▶ Solo").small())
                                .clicked()
                            {
                                *action = Action::Band(Some(i));
                            }
                            if ui.small_button("Edit character").clicked() {
                                self.selected = i;
                                *action = Action::EditCharacter;
                            }
                            if removable && ui.small_button("Remove").clicked() {
                                remove = Some(i);
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            for &id in tracks {
                                let instrument = song.track_instrument(id).unwrap();
                                let role = song
                                    .tracks
                                    .iter()
                                    .find(|t| t.id == id)
                                    .unwrap()
                                    .resolved_role(instrument.kind);
                                let sound = m
                                    .instruments
                                    .pitched_voice(role)
                                    .map_or(m.instruments.drums.name(), |v| v.name());
                                ui.colored_label(ACCENT, format!("{id}  {}", instrument.label()));
                                ui.weak(sound);
                            }
                        });
                    });
            });
        }
        if let Some(i) = remove {
            self.members.remove(i);
            self.selected = self.selected.min(self.members.len() - 1);

            self.reset();
        }
        if self.members != before && !matches!(action, Action::EditCharacter) {
            *action = Action::Stop;
            if self
                .members
                .iter()
                .map(|p| p.family)
                .ne(before.iter().map(|p| p.family))
            {
                self.reset();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lineup_round_trip_keeps_duplicate_players_and_sound_copies() {
        let mut band = Band::default();
        let file = std::env::temp_dir().join(format!("studio-lineup-{}.json", std::process::id()));
        let path = file.to_str().unwrap();
        band.members.push(band.selected().clone());
        band.members[1].instruments.drums = DrumKit::Toy;
        let members = band.members.clone();
        band.save(path, "Duet").unwrap();
        band.members.clear();
        band.load(path, "Duet").unwrap();
        assert_eq!(band.members, members);
        std::fs::remove_file(file).unwrap();
    }
    #[test]
    fn assignments_and_audible_previews_cover_one_to_eight_players() {
        let song = Song::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../data/songs/hey_jude.json"
        ))
        .unwrap();
        let mut band = Band::default();
        for count in 1..=8 {
            band.distribute(&song).unwrap();
            assert_eq!(band.parts.len(), count);
            let all = band.players(None);
            assert_eq!(
                all.iter().map(|part| part.0.len()).sum::<usize>(),
                song.tracks.len().max(count)
            );
            assert_eq!(band.players(Some(count - 1)).len(), 1);
            let mut mix = Preview::song(&song, 8000, 0., &all, &[]).unwrap();
            assert!((0..800).any(|_| mix.next().abs() > 0.001));
            band.members.push(band.catalog[7].clone());
        }
    }
}
