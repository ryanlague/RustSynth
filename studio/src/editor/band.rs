use super::*;

use engine::assignment::{Assignment, AssignmentTrack};
use engine::config::MAX_BAND_MEMBERS;
use storage::{
    bands::{self, Lineup},
    characters::{self as profiles, Profile},
};

#[derive(Clone, Copy, Default)]
struct PlayerMix {
    muted: bool,
    solo: bool,
}

pub(super) struct Band {
    mix: [PlayerMix; MAX_BAND_MEMBERS],
    pub name: String,
    catalog: Vec<Profile>,
    pub(super) members: Vec<Profile>,
    parts: Vec<Assignment>,
    selected: usize,
}
impl Default for Band {
    fn default() -> Self {
        let catalog = profiles::catalog().to_vec();
        let members = vec![catalog[0].clone()];
        Self {
            name: String::new(),
            catalog,
            members,
            selected: 0,
            parts: vec![],
            mix: Default::default(),
        }
    }
}
impl Band {
    pub fn refresh(&mut self) -> Result<(), String> {
        self.catalog = profiles::load(profiles::DIRECTORY)?;
        Ok(())
    }
    pub fn reset(&mut self) {
        self.parts.clear();
    }
    pub(super) fn ensure_parts(&mut self, song: &Song) -> Result<(), String> {
        if self.parts.is_empty() {
            self.distribute(song)?;
        }
        Ok(())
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
    pub fn save(&mut self, path: &str, name: &str) -> Result<(), String> {
        bands::save(
            path,
            &Lineup {
                name: name.into(),
                members: self.members.clone(),
            },
        )?;
        self.name = name.into();
        Ok(())
    }
    pub fn load(&mut self, path: &str, name: &str) -> Result<(), String> {
        let lineup = bands::find(path, name)?.ok_or("Select a band")?;
        self.set_lineup(lineup);
        Ok(())
    }

    pub fn set_lineup(&mut self, lineup: Lineup) {
        self.members = lineup.members;
        self.mix = Default::default();
        self.name = lineup.name;
        self.selected = 0;
        self.reset();
    }

    pub fn has_solos(&self) -> bool {
        self.mix.iter().any(|p| p.solo)
    }

    pub fn audible_players(&self) -> AudiblePlayers {
        let soloing = self.has_solos();
        self.mix.map(|p| !p.muted && (!soloing || p.solo))
    }

    fn remove_player(&mut self, index: usize) {
        self.members.remove(index);
        self.mix[index..].rotate_left(1);
        self.mix[MAX_BAND_MEMBERS - 1] = PlayerMix::default();
        if index < self.selected || self.selected == self.members.len() {
            self.selected -= 1;
        }
        self.reset();
    }

    pub fn players(&self) -> Vec<(Vec<u8>, InstrumentSet)> {
        self.members
            .iter()
            .enumerate()
            .filter_map(|(i, member)| {
                let part = self
                    .parts
                    .iter()
                    .find(|p| usize::from(p.player_id) == i + 1)?;
                Some((part.track_ids.clone(), member.instruments))
            })
            .collect()
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        song: &Song,
        action: &mut Action,
    ) -> Result<(), String> {
        let playable = song.playable_tracks().next().is_some();
        if !playable {
            self.reset();
            ui.weak("Load a song with audible tracks or check mute, solo and track levels.");
        }

        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.members.len() < MAX_BAND_MEMBERS,
                    egui::Button::new("+ Player"),
                )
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
                *action = Action::Refresh(Tab::Band);
                self.reset();
            }
            if self.mix.iter().any(|p| p.muted || p.solo)
                && ui.small_button("Clear mute & solo").clicked()
            {
                self.mix = Default::default();
                *action = Action::UpdateMix { audition: false };
            }
            ui.weak(format!(
                "{} / {MAX_BAND_MEMBERS} players",
                self.members.len()
            ));
        });
        if playable {
            self.ensure_parts(song)?;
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
                crate::theme::panel(ui)
                    .fill(if i == self.selected {
                        egui::Color32::from_rgb(29, 53, 55)
                    } else {
                        crate::theme::PANEL
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            portrait::show(ui, m, 32.);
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
                            let mix = &mut self.mix[i];
                            if ui
                                .add(egui::Button::new("Mute").small().selected(mix.muted))
                                .on_hover_text("Silence this player, even when soloed")
                                .clicked()
                            {
                                mix.muted = !mix.muted;
                                *action = Action::UpdateMix { audition: false };
                            }
                            if ui
                                .add_enabled(
                                    playable,
                                    egui::Button::new("Solo").small().selected(mix.solo),
                                )
                                .on_hover_text(
                                    "Hear all soloed players together. Mute takes priority.",
                                )
                                .clicked()
                            {
                                mix.solo = !mix.solo;
                                *action = Action::UpdateMix { audition: mix.solo };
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
                                let track = song.tracks.iter().find(|t| t.id == id).unwrap();
                                let sound = if track.audio.is_some() {
                                    "WAV recording".to_owned()
                                } else {
                                    m.instruments
                                        .pitched_voice(track.resolved_role(instrument.kind))
                                        .map_or_else(
                                            || m.instruments.drums.name(),
                                            |v| v.name().to_owned(),
                                        )
                                };
                                ui.colored_label(ACCENT, format!("{id}  {}", instrument.label()));
                                ui.weak(sound);
                            }
                        });
                    });
            });
        }
        if let Some(i) = remove {
            self.remove_player(i);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mute_wins_over_solo_and_follows_the_player_when_the_lineup_shifts() {
        let mut band = Band::default();
        band.set_lineup(bands::get("Starlight").unwrap());
        band.mix[0].solo = true;
        band.mix[2].solo = true;
        assert_eq!(band.audible_players()[..4], [true, false, true, false]);
        band.mix[2].muted = true;
        assert_eq!(band.audible_players()[..4], [true, false, false, false]);
        band.remove_player(0);
        assert!(band.audible_players().iter().all(|&on| !on));
        band.mix[1].solo = false;
        assert_eq!(band.audible_players()[..3], [true, false, true]);
        band.set_lineup(bands::get("Starlight").unwrap());
        assert!(band.audible_players().iter().all(|&on| on));
    }

    #[test]
    fn starlight_previews_the_recorded_lead_and_five_synth_parts() {
        let song = storage::songs::get("twinkle").unwrap();
        let mut band = Band::default();
        band.set_lineup(bands::get("Starlight").unwrap());
        band.ensure_parts(&song).unwrap();
        let parts = band.players();
        assert_eq!(parts.len(), 6);
        let mut tracks = parts
            .iter()
            .map(|(ids, _)| {
                assert_eq!(ids.len(), 1);
                ids[0]
            })
            .collect::<Vec<_>>();
        // Both music boxes prefer the same family and can trade parts.
        if tracks[3] == 6 {
            tracks.swap(3, 5);
        }
        assert_eq!(tracks, [1, 2, 3, 4, 5, 6]);
        let mut preview = Preview::song(&song, 44100, 0., &parts, &[]).unwrap();
        for part in &parts {
            let mut solo =
                Preview::song(&song, 44100, 0., std::slice::from_ref(part), &[]).unwrap();
            assert!(
                (0..11025).any(|_| solo.next().abs() > 0.001),
                "Silent opening for track {:?}",
                part.0
            );
        }
        assert!((0..44100).any(|_| preview.next().abs() > 0.005));
    }

    #[test]
    fn led_zeppelin_splits_kashmir_into_four_player_parts() {
        let song = storage::songs::get("kashmir").unwrap();
        let mut band = Band::default();
        band.load(bands::DIRECTORY, "Led Zeppelin").unwrap();
        band.distribute(&song).unwrap();

        assert_eq!(band.members.len(), 4);
        for (name, tracks) in [
            ("Jimmy Page", &[1][..]),
            ("John Paul Jones", &[2, 5]),
            ("John Bonham", &[3]),
            ("Robert Plant", &[4]),
        ] {
            let index = band.members.iter().position(|m| m.name == name).unwrap();
            let mut assigned = band.players().remove(index).0;
            assigned.sort_unstable();
            assert_eq!(assigned, tracks, "{name}");
        }
    }

    #[test]
    fn lineup_round_trip_keeps_duplicate_players_and_sound_copies() {
        let mut band = Band::default();
        let file = std::env::temp_dir().join(format!("studio-lineup-{}.json", std::process::id()));
        let path = file.to_str().unwrap();
        band.members.push(band.selected().clone());
        band.members[1].instruments.drums = "toy".parse::<DrumKit>().unwrap();
        let members = band.members.clone();
        band.save(path, "Duet").unwrap();
        band.members.clear();
        band.load(path, "Duet").unwrap();
        assert_eq!(band.members, members);
        std::fs::remove_file(file.join("duet.json")).unwrap();
        std::fs::remove_dir(file).unwrap();
    }
    #[test]
    fn assignments_and_audible_previews_cover_one_to_eight_players() {
        let song = engine::storage::songs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../data/songs/hey_jude.json"
        ))
        .unwrap();
        let mut band = Band::default();
        for count in 1..=MAX_BAND_MEMBERS {
            band.distribute(&song).unwrap();
            assert_eq!(band.parts.len(), count);
            let all = band.players();
            assert_eq!(
                all.iter().map(|part| part.0.len()).sum::<usize>(),
                song.tracks.len().max(count)
            );
            assert_eq!(all.len(), count);
            let mut mix = Preview::song(&song, 8000, 0., &all, &[]).unwrap();
            assert!((0..800).any(|_| mix.next().abs() > 0.001));
            band.members.push(band.catalog[7].clone());
        }
    }
}
