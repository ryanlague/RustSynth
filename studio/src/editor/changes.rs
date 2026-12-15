//! Compare editable sounds with named presets without saving editor state in the patch.
use super::{SynthSettings, TrackRole, egui};
use crate::{envelope::Adsr, theme};
use rust_synth_engine::storage::sounds::Patches;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Role(u8, TrackRole),
    Mixer(u8),
}

/// Inline patches lose their name when edited. Remember the selected library entry per target.
#[derive(Default)]
pub(super) struct References(Vec<(Target, String)>);

impl References {
    pub fn select(&mut self, target: Target, name: &str) {
        self.0.retain(|(t, _)| *t != target);
        self.0.push((target, name.to_owned()));
    }

    pub fn clear_mixer(&mut self) {
        self.0.retain(|(t, _)| matches!(t, Target::Role(..)));
    }

    pub fn resolve<'a>(
        &mut self,
        target: Target,
        current: &SynthSettings,
        library: &'a Patches,
        fallback: &'static str,
    ) -> Option<(&'a str, SynthSettings)> {
        let matches = |saved: &SynthSettings| {
            let mut saved = *saved;
            // Role mode is independent of the chosen sound.
            if matches!(target, Target::Role(..)) {
                saved.mode = current.mode;
            }
            saved == *current
        };
        let remembered = self
            .0
            .iter()
            .find(|(t, _)| *t == target)
            .map(|(_, name)| name.as_str());
        let previous = remembered.unwrap_or(fallback);
        let name = if library.get(previous).is_some_and(matches) {
            previous
        } else {
            library
                .iter()
                .find(|(_, s)| matches(s))
                .map_or(previous, |(name, _)| name.as_str())
        };
        let (name, saved) = library
            .get_key_value(name)
            .or_else(|| library.get_key_value(fallback))?;
        if remembered != Some(name) {
            self.select(target, name);
        }
        let mut saved = *saved;
        if matches!(target, Target::Role(..)) {
            saved.mode = current.mode;
        }
        Some((name, saved))
    }
}

fn chip<T: PartialEq + std::fmt::Debug + Copy>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut T,
    saved: T,
) {
    if *value == saved {
        return;
    }
    if ui
        .small_button(egui::RichText::new(label).color(theme::DYNAMICS))
        .on_hover_text(format!(
            "Saved {saved:?}\nCurrent {value:?}\nDouble-click to restore"
        ))
        .double_clicked()
    {
        *value = saved;
    }
}

fn envelope(ui: &mut egui::Ui, env: &mut Adsr, saved: Adsr) {
    let mut a = env.attack_sec();
    let mut soft = env.soft_attack_ms();
    let mut d = env.decay_sec();
    let mut s = env.sustain_level();
    let mut r = env.release_sec();
    let mut second = env.second_decay();
    let old = saved.second_decay();
    chip(ui, "Attack", &mut a, saved.attack_sec());
    chip(ui, "Soft attack", &mut soft, saved.soft_attack_ms());
    chip(ui, "Decay", &mut d, saved.decay_sec());
    chip(ui, "ADDSR", &mut second.enabled, old.enabled);
    chip(ui, "D1 level", &mut second.start_level, old.start_level);
    chip(ui, "Decay 2", &mut second.duration_sec, old.duration_sec);
    chip(ui, "Sustain", &mut s, saved.sustain_level());
    chip(ui, "Release", &mut r, saved.release_sec());
    if second.enabled && second.start_level < s {
        if s != env.sustain_level() {
            second.start_level = s;
        } else {
            s = second.start_level;
        }
    }
    *env = Adsr::new(a, d, s, r)
        .with_soft_attack_ms(soft)
        .with_second_decay(second);
}

/// Return true when the layer layout was restored so stale solo slots can be cleared.
pub(super) fn show(
    ui: &mut egui::Ui,
    name: &str,
    patch: &mut SynthSettings,
    saved: &SynthSettings,
) -> bool {
    ui.horizontal_wrapped(|ui| {
        if patch == saved {
            ui.weak(format!("Matches {name}"));
            return false;
        }
        ui.label(
            egui::RichText::new(format!("Changes from {name}"))
                .strong()
                .color(theme::DYNAMICS),
        )
        .on_hover_text("Double-click a highlighted setting to restore its saved value.");
        parameters(ui, patch, saved);
        layers(ui, patch, saved)
    })
    .inner
}

fn parameters(ui: &mut egui::Ui, patch: &mut SynthSettings, saved: &SynthSettings) {
    chip(ui, "Amplitude", &mut patch.amplitude, saved.amplitude);
    chip(ui, "Filter", &mut patch.filter, saved.filter);
    chip(
        ui,
        "Body resonance",
        &mut patch.body_resonance,
        saved.body_resonance,
    );
    if (patch.formants != saved.formants || patch.phrase != saved.phrase)
        && ui
            .small_button(egui::RichText::new("Formants").color(theme::DYNAMICS))
            .on_hover_text(
                "Double-click to restore the saved phrase, consonant, mix and five bands.",
            )
            .double_clicked()
    {
        patch.formants = saved.formants;
        patch.phrase = saved.phrase;
    }
    chip(ui, "Octave", &mut patch.octave_shift, saved.octave_shift);
    chip(ui, "Voice mode", &mut patch.mode, saved.mode);
    if patch.env != saved.env {
        envelope(ui, &mut patch.env, saved.env);
    }
    let mix = &mut patch.oscillators.mix;
    let old = saved.oscillators.mix;
    chip(
        ui,
        "Vibrato",
        &mut mix.pitch.vibrato_cents,
        old.pitch.vibrato_cents,
    );
    chip(
        ui,
        "Vibrato rate",
        &mut mix.pitch.rate_hz,
        old.pitch.rate_hz,
    );
    chip(
        ui,
        "Vibrato delay",
        &mut mix.pitch.delay_ms,
        old.pitch.delay_ms,
    );
    chip(
        ui,
        "Scoop",
        &mut mix.pitch.scoop_cents,
        old.pitch.scoop_cents,
    );
    chip(
        ui,
        "Scoop duration",
        &mut mix.pitch.scoop_ms,
        old.pitch.scoop_ms,
    );
    chip(ui, "Gain", &mut mix.gain, old.gain);
    chip(ui, "Fade", &mut mix.decay, old.decay);
    chip(ui, "Treble", &mut mix.decay_per_khz, old.decay_per_khz);
    let stretch = &mut mix.harmonic_stretch;
    chip(
        ui,
        "Bass stretch",
        &mut stretch.bass,
        old.harmonic_stretch.bass,
    );
    chip(
        ui,
        "Middle stretch",
        &mut stretch.middle,
        old.harmonic_stretch.middle,
    );
    chip(
        ui,
        "Treble stretch",
        &mut stretch.treble,
        old.harmonic_stretch.treble,
    );
    chip(ui, "String count", &mut mix.string_count, old.string_count);
}

fn layers(ui: &mut egui::Ui, patch: &mut SynthSettings, saved: &SynthSettings) -> bool {
    let original = saved.oscillators.active();
    let layers = patch.oscillators.active_mut();
    if layers.len() != original.len() {
        let label = format!("Layers {} → {}", original.len(), layers.len());
        if ui.small_button(egui::RichText::new(label).color(theme::DYNAMICS))
            .on_hover_text("Double-click to restore all saved layers and clear solo/mute. Mix controls stay unchanged.")
            .double_clicked() {
                let mix=patch.oscillators.mix;
                patch.oscillators=saved.oscillators;
                patch.oscillators.mix=mix;
                return true;
            }
        return false;
    }
    for (index, (layer, base)) in layers.iter_mut().zip(original).enumerate() {
        if layer == base {
            continue;
        }
        let label = |field: &str| format!("{} · {field}", index + 1);
        chip(ui, &label("Wave"), &mut layer.waveform, base.waveform);
        chip(ui, &label("Level"), &mut layer.level, base.level);
        chip(
            ui,
            &label("Tracking"),
            &mut layer.key_track_db_per_octave,
            base.key_track_db_per_octave,
        );
        chip(
            ui,
            &label("Velocity"),
            &mut layer.velocity_sensitivity,
            base.velocity_sensitivity,
        );
        chip(ui, &label("Damping"), &mut layer.damping, base.damping);
        chip(ui, &label("Harmonic"), &mut layer.harmonic, base.harmonic);
        chip(ui, &label("Octave"), &mut layer.octave, base.octave);
        chip(
            ui,
            &label("Detune"),
            &mut layer.detune_cents,
            base.detune_cents,
        );
        chip(ui, &label("Offset"), &mut layer.offset_hz, base.offset_hz);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::InstrumentKind;
    use egui::Event;

    #[test]
    fn changed_preset_stays_linked_to_its_role() {
        let piano = InstrumentKind::Piano.preset().settings;
        let other = InstrumentKind::Bass.preset().settings;
        let library = Patches::from([("Piano".into(), piano), ("Other".into(), other)]);
        let mut refs = References::default();
        let target = Target::Role(2, TrackRole::Lead);
        let mut selected = piano;
        refs.resolve(target, &selected, &library, "Other").unwrap();
        refs.resolve(Target::Mixer(1), &other, &library, "Other")
            .unwrap();
        selected.amplitude = 0.123;
        assert_eq!(
            refs.resolve(target, &selected, &library, "Other")
                .unwrap()
                .1,
            piano
        );
    }

    #[test]
    fn double_click_restores_only_the_requested_parameter() {
        let ctx = egui::Context::default();
        let saved = InstrumentKind::Piano.preset().settings;
        let mut sound = saved;
        sound.amplitude = 0.123;
        sound.oscillators.active_mut()[0].level = 40.;
        let mut frame = |events| {
            ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        show(ui, "Piano", &mut sound, &saved);
                    });
                },
            )
        };
        let output = frame(vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == "1 · Level" => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap();
        frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false, true, false] {
            frame(vec![Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Default::default(),
            }]);
        }
        assert_eq!(sound.oscillators, saved.oscillators);
        assert_eq!(sound.amplitude, 0.123);
    }
}
