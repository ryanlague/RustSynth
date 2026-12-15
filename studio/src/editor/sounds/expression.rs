use eframe::egui;
use rust_synth_engine::{
    oscillator::PitchMotion,
    synth::{Articulation, Consonant, Formant, Formants},
};
use std::sync::LazyLock;

struct Vowel {
    name: &'static str,
    bands: [Formant; 5],
}

impl Vowel {
    fn bundled(name: &'static str, json: &str) -> Self {
        #[derive(serde::Deserialize)]
        struct Sound {
            settings: Settings,
        }
        #[derive(serde::Deserialize)]
        struct Settings {
            formants: Formants,
        }
        let sound: Sound = serde_json::from_str(json).expect("Invalid bundled vowel");
        Self {
            name,
            bands: sound.settings.formants.bands,
        }
    }
}

// Keep the shortcuts independent of edits to a user's sound library.
// Only the five bands are copied, so the saved sound stays self-contained.
static VOWELS: LazyLock<[Vowel; 4]> = LazyLock::new(|| {
    [
        Vowel::bundled("Ah", include_str!("../../../../data/sounds/vowel_ah.json")),
        Vowel::bundled("Ee", include_str!("../../../../data/sounds/vowel_ee.json")),
        Vowel::bundled("Oh", include_str!("../../../../data/sounds/vowel_oh.json")),
        Vowel::bundled("Oo", include_str!("../../../../data/sounds/vowel_oo.json")),
    ]
});

fn syllable(formants: &Formants) -> String {
    let Some(vowel) = VOWELS.iter().find(|v| v.bands == formants.bands) else {
        return "Custom".into();
    };
    let Some(art) = formants.articulation else {
        return vowel.name.into();
    };
    let ending = match vowel.name {
        "Ah" => "a",
        "Oh" => "oh",
        "Ee" => "ee",
        _ => "oo",
    };
    format!("{:?}{ending}", art.consonant)
}

pub(super) fn vocal(ui: &mut egui::Ui, settings: &mut Option<Formants>) {
    let Some(formants) = settings else {
        ui.horizontal_wrapped(|ui| {
            if ui.button("+ Add formants").clicked() {
                *settings = Some(Formants {
                    bands: VOWELS[0].bands,
                    ..Default::default()
                });
            }
            ui.weak("Add a vowel and an optional consonant. Try a sawtooth for a rich source.");
        });
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label("Consonant");
        let mut choice = formants.articulation.map(|art| art.consonant);
        ui.selectable_value(&mut choice, None, "None");
        for (c, help) in [
            (Consonant::B, "Rounded burst"),
            (Consonant::D, "Bright burst"),
            (Consonant::M, "Soft hum"),
            (Consonant::L, "Smooth, open start"),
            (Consonant::N, "Brighter nasal hum"),
            (Consonant::H, "Breathy start"),
            (Consonant::T, "Sharp puff of air"),
        ] {
            ui.selectable_value(&mut choice, Some(c), format!("{c:?}"))
                .on_hover_text(help);
        }
        if choice != formants.articulation.map(|art| art.consonant) {
            formants.articulation = choice.map(|consonant| Articulation {
                consonant,
                transition_ms: formants.articulation.map_or(
                    match consonant {
                        Consonant::M | Consonant::N => 90,
                        Consonant::L | Consonant::H => 75,
                        _ => 55,
                    },
                    |a| a.transition_ms,
                ),
            });
        }
    });
    let mut open_custom = false;
    ui.horizontal_wrapped(|ui| {
        ui.label("Vowel");
        for v in VOWELS.iter() {
            if ui
                .selectable_label(formants.bands == v.bands, v.name)
                .on_hover_text("Replace only the five resonance bands.")
                .clicked()
            {
                formants.bands = v.bands;
            }
        }
        let label = syllable(formants);
        open_custom = ui
            .selectable_label(label == "Custom", "Custom")
            .on_hover_text("Open the five bands. Editing any value creates a custom vowel.")
            .clicked();
        ui.separator();
        ui.weak("Syllable");
        ui.colored_label(
            crate::theme::DYNAMICS,
            egui::RichText::new(label).strong().size(18.),
        );
    });
    let remove = ui
        .horizontal_wrapped(|ui| {
            if let Some(art) = &mut formants.articulation {
                ui.add(
                    egui::Slider::new(&mut art.transition_ms, Articulation::DURATION)
                        .suffix(" ms")
                        .text("Transition"),
                )
                .on_hover_text("Time to reach the vowel. Legato notes share one consonant.");
            }
            ui.add(
                egui::Slider::new(&mut formants.mix, 0..=100)
                    .suffix("%")
                    .text("Mix"),
            )
            .on_hover_text("0% bypasses both consonant and vowel while keeping your settings.");
            ui.button("Remove")
                .on_hover_text("Remove vocal articulation from this sound.")
                .clicked()
        })
        .inner;
    if remove {
        *settings = None;
        return;
    }
    egui::CollapsingHeader::new("Advanced formant settings")
        .open(open_custom.then_some(true))
        .show(ui, |ui| bands(ui, formants));
}

fn bands(ui: &mut egui::Ui, formants: &mut Formants) {
    egui::Grid::new("formant_bands")
        .striped(true)
        .spacing([14., 4.])
        .show(ui, |ui| {
            ui.weak("Band");
            ui.label("Center (Hz)")
                .on_hover_text("The resonance stays at this frequency as you change notes.");
            ui.label("Width (Hz)")
                .on_hover_text("Wider bands let more neighboring harmonics through.");
            ui.label("Level (dB)")
                .on_hover_text("Adjust how strongly this resonance colors the vowel.");
            ui.end_row();
            for (i, band) in formants.bands.iter_mut().enumerate() {
                ui.strong(format!("F{}", i + 1));
                ui.add(
                    egui::DragValue::new(&mut band.frequency_hz)
                        .speed(5.)
                        .range(Formant::FREQUENCY),
                );
                ui.add(egui::DragValue::new(&mut band.bandwidth_hz).range(Formant::BANDWIDTH));
                ui.add(
                    egui::DragValue::new(&mut band.level_db)
                        .speed(0.2)
                        .range(Formant::LEVEL),
                );
                ui.end_row();
            }
        });
}

pub(super) fn pitch(ui: &mut egui::Ui, pitch: &mut PitchMotion) {
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::Slider::new(&mut pitch.vibrato_cents, 0..=PitchMotion::MAX_VIBRATO)
                .suffix(" ct")
                .text("Vibrato"),
        )
        .on_hover_text("100 cents is one semitone. Set to zero for steady pitch.");
        ui.label("Rate");
        ui.add(
            egui::DragValue::new(&mut pitch.rate_hz)
                .range(PitchMotion::RATE)
                .speed(0.05)
                .suffix(" Hz"),
        )
        .on_hover_text("How many times the pitch moves up and down per second.");
        ui.label("Delay");
        ui.add(
            egui::DragValue::new(&mut pitch.delay_ms)
                .range(0..=PitchMotion::MAX_DELAY)
                .suffix(" ms"),
        )
        .on_hover_text("Wait this long before fading in vibrato.");
    });
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::Slider::new(&mut pitch.scoop_cents, 0..=PitchMotion::MAX_SCOOP)
                .suffix(" ct")
                .text("Pitch scoop"),
        )
        .on_hover_text(
            "How far below the target pitch each new note starts. Set to zero to disable.",
        );
        ui.label("Duration");
        ui.add(
            egui::DragValue::new(&mut pitch.scoop_ms)
                .range(PitchMotion::SCOOP_TIME)
                .suffix(" ms"),
        )
        .on_hover_text("Time to glide up to the played pitch.");
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_syllables_keeps_mix_and_transition() {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let mut settings = Some(Formants {
            mix: 68,
            bands: VOWELS[0].bands,
            articulation: Some(Articulation {
                consonant: Consonant::D,
                transition_ms: 42,
            }),
        });
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(560., 640.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| vocal(ui, &mut settings));
                },
            )
        };
        let find = |frame: &egui::FullOutput, label: &str| {
            frame
                .shapes
                .iter()
                .find_map(|s| {
                    if let egui::Shape::Text(t) = &s.shape
                        && t.galley.job.text == label
                    {
                        let pos = t.pos + t.galley.rect.center().to_vec2();
                        return s.clip_rect.contains(pos).then_some(pos);
                    }
                    None
                })
                .unwrap_or_else(|| panic!("Missing {label}"))
        };
        draw(vec![]);
        for (button, expected) in [
            ("B", "Ba"),
            ("Oo", "Boo"),
            ("L", "Loo"),
            ("Custom", "Width (Hz)"),
        ] {
            let pos = find(&draw(vec![]), button);
            draw(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                draw(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }]);
            }
            find(&draw(vec![]), expected);
        }
        let result = settings.unwrap();
        assert_eq!(result.mix, 68);
        assert_eq!(result.articulation.unwrap().transition_ms, 42);
    }

    #[test]
    fn syllable_follows_the_actual_bands_and_consonant() {
        let mut f = Formants {
            mix: 70,
            articulation: Some(Articulation {
                consonant: Consonant::D,
                transition_ms: 41,
            }),
            ..Default::default()
        };
        for (v, label) in VOWELS.iter().zip(["Da", "Dee", "Doh", "Doo"]) {
            f.bands = v.bands;
            assert_eq!(syllable(&f), label);
        }
        f.bands[0].frequency_hz += 1;
        assert_eq!(syllable(&f), "Custom");
    }
}
