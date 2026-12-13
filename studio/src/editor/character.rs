//! A character draft is independent of both the song and the band lineup.
use super::*;
use crate::synth::VoiceMode;
use egui::{RichText, Stroke, vec2};
use rust_synth_engine::instrument_set::KitFile;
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
    let stacked = ui.layout().is_vertical();
    if stacked {
        ui.label("Sound");
    }
    sound_picker::role(ui, v, patches);
    if stacked {
        ui.label("Voice mode");
    }
    let original = v.settings().mode;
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
        edited_kit: Option<&KitFile>,
        patches: &storage::sounds::Patches,
        player: usize,
        action: &mut Action,
    ) {
        let member = &mut self.profile;
        let before = (member.family, member.instruments);
        ui.add_space(8.);
        identity(ui, member, player, action);
        ui.add_space(12.);
        let set = &mut member.instruments;
        if ui.available_width() >= 580. {
            ui.columns(3, |columns| {
                for (column, role) in columns.iter_mut().zip(PITCHED_ROLES) {
                    voice_card(column, role, set, patches, action);
                }
            });
        } else {
            for role in PITCHED_ROLES {
                voice_card(ui, role, set, patches, action);
                ui.add_space(6.);
            }
        }
        ui.add_space(12.);
        drums(ui, set, edited_kit, action);
        if before != (member.family, member.instruments) && matches!(action, Action::None) {
            *action = Action::Stop;
        }
    }
}

fn card(ui: &mut egui::Ui, fill: Color32, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(fill)
        .corner_radius(10)
        .stroke(Stroke::new(1_f32, Color32::from_white_alpha(24)))
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 7.;
            ui.spacing_mut().interact_size.y = 26.;
            content(ui);
        });
}

const PANEL: Color32 = Color32::from_rgb(32, 36, 42);

fn identity(ui: &mut egui::Ui, profile: &mut Profile, player: usize, action: &mut Action) {
    card(ui, Color32::from_rgb(25, 46, 47), |ui| {
        ui.horizontal(|ui| {
            songbird(ui);
            let name = RichText::new(&profile.name)
                .size(26.)
                .strong()
                .color(Color32::WHITE);
            let name_width = ui.available_width() - 128. - ui.spacing().item_spacing.x;
            ui.allocate_ui(vec2(name_width.max(40.), 48.), |ui| {
                ui.add(egui::Label::new(name).truncate())
                    .on_hover_text(&profile.name);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_sized(
                        [128., 30.],
                        egui::Button::new(format!("Use on Player {player}")),
                    )
                    .on_hover_text("Assign this character and open the Band Simulator")
                    .clicked()
                {
                    *action = Action::ApplyCharacter;
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Preferred family")
                .on_hover_text("The conductor favors this family when assigning parts.");
            for family in Family::ALL {
                let selected = profile.family == family;
                let mut button = egui::Button::selectable(selected, family.name());
                if selected {
                    button = button.fill(Color32::from_rgb(30, 107, 94));
                }
                if ui.add(button).clicked() {
                    profile.family = family;
                }
            }
        });
    });
}

fn songbird(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(48., 48.), egui::Sense::hover());
    let p = ui.painter();
    let at = |x, y| rect.min + vec2(x, y);
    p.circle_filled(rect.center(), 24., Color32::from_rgb(13, 31, 34));
    let triangle = |points: [egui::Pos2; 3], color| {
        p.add(egui::Shape::convex_polygon(
            points.into(),
            color,
            Stroke::NONE,
        ));
    };
    triangle([at(6., 25.), at(20., 27.), at(19., 35.)], ACCENT);
    p.circle_filled(at(23., 26.), 12., ACCENT);
    triangle([at(35., 16.), at(43., 20.), at(34., 22.)], GOLD);
    p.circle_filled(at(29., 19.), 9., ACCENT);
    p.circle_filled(at(32., 17.), 2., PANEL);
    p.circle_filled(at(19., 26.), 7., Color32::from_rgb(41, 133, 125));
}

fn voice_card(
    ui: &mut egui::Ui,
    (role, title): (TrackRole, &str),
    set: &mut InstrumentSet,
    patches: &storage::sounds::Patches,
    action: &mut Action,
) {
    let (color, pitch) = match role {
        TrackRole::Lead => (ACCENT, 69),
        TrackRole::Chordal => (Color32::from_rgb(169, 188, 255), 60),
        TrackRole::Bass => (GOLD, 48),
        TrackRole::Percussion => unreachable!(),
    };
    ui.push_id(title, |ui| {
        card(ui, PANEL, |ui| {
            let v = set.pitched_voice_mut(role).expect("pitched role");
            ui.horizontal(|ui| {
                ui.colored_label(color, RichText::new(title).size(19.).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(format!("▶ {}", note_name(pitch)))
                        .on_hover_text(format!("Preview {title}"))
                        .clicked()
                    {
                        *action = Action::note(v.settings(), pitch, 1., Velocity::default(), 0.65);
                    }
                });
            });
            ui.spacing_mut().combo_width = ui.available_width();
            voice(ui, v, patches);
            ui.add_space(3.);
            let edit =
                egui::Button::new(RichText::new(format!("Edit {title}")).color(color).strong())
                    .fill(color.gamma_multiply(0.12));
            if ui.add_sized([ui.available_width(), 30.], edit).clicked() {
                *action = Action::EditVoice(role);
            }
        });
    });
}

fn drums(
    ui: &mut egui::Ui,
    set: &mut InstrumentSet,
    edited: Option<&KitFile>,
    action: &mut Action,
) {
    card(ui, PANEL, |ui| {
        let coral = Color32::from_rgb(255, 160, 142);
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(coral, RichText::new("Drums").size(19.).strong());
            ui.add_enabled_ui(edited.is_none(), |ui| kit_picker(ui, &mut set.drums))
                .response
                .on_disabled_hover_text("Save or reset your kit edits before switching kits");
            if ui.button("Edit kit").clicked() {
                *action = Action::EditKit;
            }
        });
        let columns = if ui.available_width() >= 540. { 4. } else { 2. };
        let width = (ui.available_width() + ui.spacing().item_spacing.x) / columns
            - ui.spacing().item_spacing.x;
        ui.horizontal_wrapped(|ui| {
            for (kind, pitch) in [
                (InstrumentKind::Kick, 36),
                (InstrumentKind::Snare, 38),
                (InstrumentKind::HiHat, 42),
                (InstrumentKind::NoiseTom, 47),
            ] {
                let pad = egui::Button::new(
                    RichText::new(format!("▶ {}", kind.preset().name)).color(coral),
                )
                .fill(coral.gamma_multiply(0.12));
                if ui.add_sized([width, 42.], pad).clicked() {
                    *action = Action::note(
                        edited.map_or_else(
                            || set.sound(kind, TrackRole::Percussion),
                            |k| k.sounds[&kind],
                        ),
                        edited.map_or_else(
                            || set.drums.default_pitch(kind, pitch),
                            |k| k.pitches.get(&kind).copied().unwrap_or(pitch),
                        ),
                        1.,
                        Velocity::default(),
                        0.3,
                    );
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn role_cards_fit_the_minimum_window_and_stack_in_narrow_views() {
        for width in [380., 620., 1080.] {
            let ctx = egui::Context::default();
            let mut designer = CharacterDesigner::default();
            let mut draw = || {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 1400.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            designer.show(ui, None, &Default::default(), 1, &mut Action::None);
                        });
                    },
                )
            };
            draw();
            let frame = draw();
            let position = |label: &str| {
                frame
                    .shapes
                    .iter()
                    .find_map(|shape| {
                        if let egui::Shape::Text(t) = &shape.shape
                            && t.galley.job.text == label
                        {
                            assert!(
                                t.pos.x + t.galley.size().x < width,
                                "{label} overflows at {width}"
                            );
                            return Some(t.pos);
                        }
                        None
                    })
                    .unwrap_or_else(|| panic!("{label} missing at {width}"))
            };
            assert!(position(&designer.profile.name).x < 100.);
            let lead = position("Edit Lead");
            let chords = position("Edit Chords");
            let bass = position("Edit Bass");
            if width < 620. {
                assert!(lead.y < chords.y && chords.y < bass.y);
            } else {
                assert_eq!(lead.y, chords.y);
                assert_eq!(lead.y, bass.y);
                assert!(lead.x < chords.x && chords.x < bass.x);
            }
            assert!(position("Edit kit").y > bass.y);
            assert!(position("Use on Player 1").y < lead.y);
        }
    }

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
