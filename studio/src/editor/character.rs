//! A character draft is independent of both the song and the band lineup.
use super::*;
use crate::synth::VoiceMode;
use figurine::profiles::{self, Profile};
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
            profile: profiles::builtins()
                .into_iter()
                .find(|p| p.name == "Linnet")
                .unwrap(),
        }
    }
}

fn voice(ui: &mut egui::Ui, v: &mut PitchedVoice, patches: &sounds::Patches) {
    let label = v.patch.map_or(v.preset.name(), |s| {
        patches
            .iter()
            .find(|(_, p)| **p == s)
            .map_or("Custom", |(n, _)| n.as_str())
    });
    egui::ComboBox::from_id_salt("timbre")
        .selected_text(label)
        .show_ui(ui, |ui| {
            for p in sounds::PRESETS {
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
                ui.weak("My sounds");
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
    pub fn custom_name(&self) -> Option<String> {
        (self.profile.id >= 128).then(|| self.profile.name.clone())
    }
    pub fn save(&mut self, path: &str, name: &str) -> Result<(), String> {
        let mut list = profiles::load(path)?;
        let mut profile = self.profile.clone();
        profile.name = name.trim().into();
        if let Some(old) = list
            .iter_mut()
            .find(|p| p.name.eq_ignore_ascii_case(&profile.name))
        {
            profile.id = old.id;
            *old = profile.clone();
        } else {
            profile.id = (128..=255)
                .find(|id| !list.iter().any(|p| p.id == *id))
                .ok_or("Character library is full")?;
            list.push(profile.clone());
        }
        profiles::save(path, &list)?;
        self.profile = profile;
        Ok(())
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        patches: &sounds::Patches,
        player: usize,
        action: &mut Action,
    ) {
        let member = &mut self.profile;
        let before = member.clone();
        ui.horizontal_wrapped(|ui| {
            ui.heading(&member.name);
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
        panel(ui, "Pitched instruments", |ui| {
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
                    })
                });
            }
        });
        panel(ui, "Drums", |ui| {
            ui.horizontal_wrapped(|ui| {
                kit_picker(ui, &mut set.drums);
                for (kind, pitch) in [
                    (InstrumentKind::Kick, 36),
                    (InstrumentKind::Snare, 38),
                    (InstrumentKind::HiHat, 42),
                    (InstrumentKind::NoiseTom, 47),
                ] {
                    if ui.button(format!("▶ {}", kind.preset().name)).clicked() {
                        *action = Action::Note(
                            set.sound(kind, TrackRole::Percussion),
                            set.drums.default_pitch(kind, pitch),
                            1.,
                            0.3,
                        );
                    }
                }
            });
        });
        if before != *member && matches!(action, Action::None) {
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
        assert!(designer.save(path, "Linnet").is_err());
        designer.profile.instruments.drums = DrumKit::Toy;
        designer.save(path, "Pipit").unwrap();
        assert_eq!(band.selected().name, "Linnet");
        let saved = profiles::load(path).unwrap().remove(0);
        assert_eq!(saved, designer.profile);
        band.apply(saved);
        assert_eq!(band.selected().name, "Pipit");
        std::fs::remove_file(file).unwrap();
    }
}
