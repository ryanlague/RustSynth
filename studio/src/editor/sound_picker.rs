//! All entries are individual sounds. Choosing one only changes the current target.
use super::*;
use engine::instrument_set::PitchedVoice;
use storage::sounds::Patches;

pub(super) fn matching_name<'a>(library: &'a Patches, settings: &SynthSettings) -> Option<&'a str> {
    library
        .iter()
        .find(|(_, sound)| *sound == settings)
        .map(|(name, _)| name.as_str())
}

fn picker<'a>(
    ui: &mut egui::Ui,
    library: &'a Patches,
    label: &str,
) -> Option<(&'a str, SynthSettings)> {
    let combo = egui::ComboBox::from_id_salt("timbre")
        .selected_text(label)
        .truncate()
        .height(340.)
        .show_ui(ui, |ui| {
            let mut choice = None;
            for (name, sound) in library {
                let mut entry = ui.selectable_label(name == label, name);
                if let Some(phrase) = &sound.phrase {
                    entry = entry.on_hover_ui(|ui| {
                        ui.strong(format!(
                            "{} steps · {}",
                            phrase.steps().len(),
                            phrase.playback.label()
                        ));
                        ui.label(
                            phrase
                                .steps()
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join(" · "),
                        );
                    });
                }
                if entry.clicked() {
                    choice = Some((name.as_str(), *sound));
                }
            }
            choice
        });
    combo.response.on_hover_text(label);
    combo.inner.flatten()
}

pub(super) fn role_name(voice: &PitchedVoice, library: &Patches) -> String {
    let Some(patch) = voice.patch else {
        return voice.name();
    };
    // Voice mode is a separate control on the character card.
    matching_name(library, &patch)
        .or_else(|| {
            library
                .iter()
                .find(|(_, sound)| {
                    SynthSettings {
                        mode: patch.mode,
                        ..**sound
                    } == patch
                })
                .map(|(name, _)| name.as_str())
        })
        .unwrap_or("Custom")
        .to_owned()
}

pub(super) fn role(ui: &mut egui::Ui, voice: &mut PitchedVoice, library: &Patches) {
    let label = role_name(voice, library);
    if let Some((name, sound)) = picker(ui, library, &label) {
        voice.select(name, sound);
    }
}

pub(super) fn mixer(ui: &mut egui::Ui, patch: &mut SynthSettings, library: &Patches) {
    let label = matching_name(library, patch).unwrap_or("Custom");
    if let Some((_, settings)) = picker(ui, library, label) {
        *patch = settings;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::VoiceMode;

    #[test]
    fn a_new_sound_keeps_its_name_and_the_roles_voice_mode() {
        let mut voice = InstrumentSet::default().bass;
        let mut sound = InstrumentKind::Piano.preset().settings;
        sound.mode = VoiceMode::Polyphonic;
        let library = Patches::from([("My piano".into(), sound)]);
        voice.select("My piano", sound);
        assert_eq!(voice.settings().mode, VoiceMode::Monophonic);
        assert_eq!(role_name(&voice, &library), "My piano");
        voice.patch.as_mut().unwrap().amplitude *= 0.5;
        assert_eq!(role_name(&voice, &library), "Custom");
    }
}
