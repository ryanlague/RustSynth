use eframe::egui;
use engine::{
    config::MAX_SYLLABLES,
    phrase::{Phrase, PhrasePlayback},
    syllable::{Syllable, Vowel},
};
use engine::{
    oscillator::PitchMotion,
    synth::{Articulation, Consonant, Formant, Formants},
};

fn syllable(f: &Formants) -> String {
    if Vowel::identify(&f.bands) == Vowel::Custom {
        "Custom".into()
    } else {
        Syllable::from_formants(*f).to_string()
    }
}

fn edit_steps(
    ui: &mut egui::Ui,
    phrase: &mut Phrase,
    selected: &mut usize,
    playing: Option<usize>,
) {
    let count = phrase.steps().len();
    *selected = (*selected).min(count - 1);
    ui.horizontal_wrapped(|ui| {
        ui.weak("Order");
        for mode in [
            PhrasePlayback::Sequential,
            PhrasePlayback::Shuffle,
            PhrasePlayback::Random,
            PhrasePlayback::PingPong,
        ] {
            ui.selectable_value(&mut phrase.playback, mode, mode.label());
        }
    });
    ui.horizontal_wrapped(|ui| {
        for (i, step) in phrase.steps().iter().enumerate() {
            let mut label = egui::RichText::new(format!("{}  {step}", i + 1));
            if playing == Some(i) {
                label = label.color(crate::theme::DYNAMICS).strong();
            }
            ui.selectable_value(selected, i, label);
        }
    });
    ui.horizontal_wrapped(|ui| {
        let i = *selected;
        ui.strong(format!("Step {} of {count}", i + 1));
        let phrase_step = phrase.steps()[i];
        let mut add = |label, position, step| {
            if ui
                .add_enabled(count < MAX_SYLLABLES, egui::Button::new(label))
                .on_disabled_hover_text(format!("Maximum of {MAX_SYLLABLES} steps"))
                .clicked()
            {
                phrase.insert(position, step).expect("step within capacity");
                *selected = position;
            }
        };
        add(
            "+ Add",
            count,
            Syllable {
                vowel: Vowel::Ah,
                consonant: None,
                transition_ms: Articulation::DEFAULT_TRANSITION_MS,
            },
        );
        add("Duplicate", i + 1, phrase_step);
        for (label, j) in [("←", i.wrapping_sub(1)), ("→", i + 1)] {
            if ui
                .add_enabled(j < count, egui::Button::new(label))
                .clicked()
            {
                phrase.steps_mut().swap(i, j);
                *selected = j;
            }
        }
        if ui
            .add_enabled(count > 1, egui::Button::new("Delete step"))
            .clicked()
        {
            phrase.remove(i).expect("valid step");
            *selected = i.min(count - 2);
        }
    });
}

pub(super) fn vocal(
    ui: &mut egui::Ui,
    settings: &mut Option<Formants>,
    phrase: &mut Option<Phrase>,
    selected: &mut usize,
    playing: Option<usize>,
) {
    let Some(formants) = settings else {
        ui.horizontal_wrapped(|ui| {
            if ui.button("+ Add formants").clicked() {
                *settings = Some(Formants {
                    bands: Vowel::Ah.bands(Formants::default().bands),
                    ..Default::default()
                });
            }
            ui.weak("Add a vowel and an optional consonant. Try a sawtooth for a rich source.");
        });
        return;
    };
    ui.horizontal_wrapped(|ui| {
        if ui
            .selectable_label(phrase.is_none(), "Single")
            .on_hover_text("Keep only the selected syllable")
            .clicked()
            && let Some(pattern) = phrase.take()
        {
            *formants =
                pattern.steps()[(*selected).min(pattern.steps().len() - 1)].apply(*formants);
            *selected = 0;
        }
        if ui.selectable_label(phrase.is_some(), "Phrase").clicked() && phrase.is_none() {
            *phrase = Some(Phrase::new(Syllable::from_formants(*formants)));
            *selected = 0;
        }
        if phrase.is_some() {
            ui.weak("One step per note or chord. Mix and custom bands are shared.");
        }
    });
    let remove = if let Some(pattern) = phrase {
        edit_steps(ui, pattern, selected, playing);
        let mut edited = pattern.steps()[*selected].apply(*formants);
        let before = edited;
        let remove = controls(ui, &mut edited);
        formants.mix = edited.mix;
        if before.bands != edited.bands || before.articulation != edited.articulation {
            let step = Syllable::from_formants(edited);
            if step.vowel == Vowel::Custom {
                formants.bands = edited.bands;
            }
            pattern.steps_mut()[*selected] = step;
        }
        remove
    } else {
        controls(ui, formants)
    };
    if remove {
        *settings = None;
        *phrase = None;
        *selected = 0;
    }
}

fn controls(ui: &mut egui::Ui, formants: &mut Formants) -> bool {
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
        for v in Vowel::STANDARD.into_iter() {
            if ui
                .selectable_label(Vowel::identify(&formants.bands) == v, format!("{v:?}"))
                .on_hover_text("Replace only the five resonance bands.")
                .clicked()
            {
                formants.bands = v.bands(formants.bands);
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
            ui.button("Remove vocals")
                .on_hover_text("Remove vocal articulation from this sound.")
                .clicked()
        })
        .inner;

    egui::CollapsingHeader::new("Advanced formant settings")
        .open(open_custom.then_some(true))
        .show(ui, |ui| bands(ui, formants));
    remove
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
            bands: Vowel::Ah.bands(Formants::default().bands),
            articulation: Some(Articulation {
                consonant: Consonant::D,
                transition_ms: 42,
            }),
        });
        let mut phrase = None;
        let mut selected = 0;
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
                    egui::CentralPanel::default().show(ctx, |ui| {
                        vocal(ui, &mut settings, &mut phrase, &mut selected, None)
                    });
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
            ("Phrase", "Duplicate"),
            ("Duplicate", "2  Loo"),
            ("M", "Moo"),
            ("←", "1  Moo"),
            ("Delete step", "1  Loo"),
            ("Single", "Loo"),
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
        for (v, label) in Vowel::STANDARD.into_iter().zip(["Da", "Dee", "Doh", "Doo"]) {
            f.bands = v.bands(f.bands);
            assert_eq!(syllable(&f), label);
        }
        f.bands[0].frequency_hz += 1;
        assert_eq!(syllable(&f), "Custom");
    }
}
