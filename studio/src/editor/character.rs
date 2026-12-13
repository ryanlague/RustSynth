//! A character draft is independent of both the song and the band lineup.
use super::*;
use crate::synth::VoiceMode;
use rust_synth_engine::storage::characters::{self as profiles, Profile};
use rust_synth_engine::{
    instrument_set::PitchedVoice,
    instrument_type::{Family, TrackRole},
};

pub(super) struct CharacterDesigner {
    pub profile: Profile,
}
impl Default for CharacterDesigner {
    fn default() -> Self {
        Self {
            profile: profiles::catalog()[0].clone(),
        }
    }
}

pub(super) fn voice(ui: &mut egui::Ui, v: &mut PitchedVoice, patches: &storage::sounds::Patches) {
    let label = v.patch.map_or(v.preset.name(), |s| {
        patches
            .iter()
            .find(|(_, p)| **p == s)
            .map_or("Custom", |(n, _)| n.as_str())
    });
    egui::ComboBox::from_id_salt("timbre")
        .selected_text(label)
        .show_ui(ui, |ui| {
            for p in rust_synth_engine::instrument_set::PitchedPreset::all() {
                if ui
                    .selectable_label(v.patch.is_none() && v.preset == p, p.name())
                    .clicked()
                {
                    v.patch = None;
                    v.preset = p;
                }
            }
            if !patches.is_empty() {
                ui.separator();
                ui.weak("Patches");
            }
            for (name, sound) in patches {
                if ui.selectable_label(v.patch == Some(*sound), name).clicked() {
                    v.patch = Some(*sound);
                }
            }
        });
    let original = v
        .patch
        .map(|p| p.mode)
        .or(v.mode)
        .unwrap_or(VoiceMode::Polyphonic);
    let mut mode = original;
    egui::ComboBox::from_id_salt("voice_mode")
        .selected_text(mode.name())
        .show_ui(ui, |ui| {
            for m in [
                VoiceMode::Polyphonic,
                VoiceMode::Monophonic,
                VoiceMode::Legato,
            ] {
                ui.selectable_value(&mut mode, m, m.name());
            }
        });
    if mode != original {
        if let Some(p) = &mut v.patch {
            p.mode = mode;
        } else {
            v.mode = Some(mode);
        }
    }
}
impl CharacterDesigner {
    pub fn save(&mut self, path: &str, name: &str) -> Result<(), String> {
        self.profile = profiles::save_as(path, name, &self.profile)?;
        Ok(())
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        edited_kit: Option<&rust_synth_engine::instrument_set::KitFile>,
        patches: &storage::sounds::Patches,
        player: usize,
        action: &mut Action,
    ) {
        let member = &mut self.profile;
        let before = (member.family, member.instruments);
        ui.horizontal_wrapped(|ui| {
            ui.heading(&member.name);
            if ui.button("Edit song").clicked() {
                *action = Action::EditSong;
            }
            if ui.button(format!("Use on Player {player}")).clicked() {
                *action = Action::ApplyCharacter;
            }
        });
        ui.weak("Load a character to start from its sounds. Save under a new name to keep the original.");
        panel(ui, "Preferred instrument family", |ui| {
            ui.horizontal_wrapped(|ui| {
                for family in Family::ALL {
                    ui.selectable_value(&mut member.family, family, family.name());
                }
            });
        });
        let set = &mut member.instruments;
        panel(ui, "Character sounds", |ui| {
            for (title, role, kind, pitch) in [
                ("Lead", TrackRole::Lead, InstrumentKind::LeadVoice, 69),
                ("Chords", TrackRole::Chordal, InstrumentKind::Keys, 60),
                ("Bass", TrackRole::Bass, InstrumentKind::Bass, 48),
            ] {
                ui.push_id(title, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(format!("▶ {title}")).clicked() {
                            *action = Action::Note(set.sound(kind, role), pitch, 1., 0.65);
                        }
                        let v = match role {
                            TrackRole::Lead => &mut set.lead,
                            TrackRole::Chordal => &mut set.chordal,
                            TrackRole::Bass => &mut set.bass,
                            _ => unreachable!(),
                        };
                        voice(ui, v, patches);
                        if ui.button(format!("Edit {title}")).clicked() {
                            *action = Action::EditVoice(role);
                        }
                    })
                });
            }
        });
        panel(ui, "Drums", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(edited_kit.is_none(), |ui| kit_picker(ui, &mut set.drums))
                    .response
                    .on_disabled_hover_text("Save or reset your kit edits before switching kits");
                if ui.button("Edit kit").clicked() {
                    *action = Action::EditKit;
                }
                for (kind, pitch) in [
                    (InstrumentKind::Kick, 36),
                    (InstrumentKind::Snare, 38),
                    (InstrumentKind::HiHat, 42),
                    (InstrumentKind::NoiseTom, 47),
                ] {
                    if ui.button(format!("▶ {}", kind.preset().name)).clicked() {
                        *action = Action::Note(
                            edited_kit.map_or_else(
                                || set.sound(kind, TrackRole::Percussion),
                                |k| k.sounds[&kind],
                            ),
                            edited_kit.map_or_else(
                                || set.drums.default_pitch(kind, pitch),
                                |k| k.pitches.get(&kind).copied().unwrap_or(pitch),
                            ),
                            1.,
                            0.3,
                        );
                    }
                }
            });
        });
        if before != (member.family, member.instruments) && matches!(action, Action::None) {
            *action = Action::Stop;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saving_a_character_does_not_change_the_band_until_applied() {
        let mut band = band::Band::default();
        let mut designer = CharacterDesigner {
            profile: band.selected().clone(),
        };
        let file =
            std::env::temp_dir().join(format!("character-draft-{}.json", std::process::id()));
        let path = file.to_str().unwrap();
        let original = band.selected().clone();
        assert!(designer.save(path, "").is_err());
        designer.profile.instruments.drums = "toy".parse::<DrumKit>().unwrap();
        designer.save(path, "Pipit").unwrap();
        assert_eq!(band.selected(), &original);
        let saved = profiles::load(path).unwrap().remove(0);
        assert_eq!(saved, designer.profile);
        band.apply(saved);
        assert_eq!(band.selected().name, "Pipit");
        std::fs::remove_file(file.join("pipit.json")).unwrap();
        std::fs::remove_dir(file).unwrap();
    }
}
