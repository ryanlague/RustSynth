use super::*;
use crate::{
    envelope::Adsr,
    presets::synth_presets,
    synth::{ToneFilter, VoiceMode},
    synth_ui::WAVEFORM_SHORTCUTS,
};
use rust_synth_engine::{
    instrument_set::{InstrumentSet, PitchedPreset},
    instrument_type::TrackRole,
};
use std::collections::BTreeMap;

pub(super) const SOUNDS: &str = "data/sounds.json";
pub(super) type Patches = BTreeMap<String, SynthSettings>;
pub(super) const PRESETS: [PitchedPreset; 8] = [
    PitchedPreset::Standard,
    PitchedPreset::Piano,
    PitchedPreset::Mellow,
    PitchedPreset::Strings,
    PitchedPreset::Chiptune,
    PitchedPreset::MusicBox,
    PitchedPreset::Marimba,
    PitchedPreset::ReedOrgan,
];

pub(super) fn read(path: &str) -> Result<Patches, String> {
    let bytes = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Patches::new()),
        r => r.map_err(|e| e.to_string())?,
    };
    let patches: Patches = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    for patch in patches.values() {
        patch.validate()?;
    }
    Ok(patches)
}
pub(super) fn save(path: &str, name: &str, patch: SynthSettings) -> Result<Patches, String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err("Enter a sound name of 1–64 bytes".into());
    }
    patch.validate()?;
    let mut patches = read(path)?;
    patches.insert(name.into(), patch);
    crate::song::write_json_file(
        path,
        &serde_json::to_vec_pretty(&patches).map_err(|e| e.to_string())?,
    )?;
    Ok(patches)
}

pub(super) struct Designer {
    pub library: Patches,

    pub target: u8,
    track: Option<u8>,
    pitch: u8,
    duration: f64,
    preset: PitchedPreset,
}
impl Default for Designer {
    fn default() -> Self {
        Self {
            library: Patches::new(),

            target: 0,
            track: None,
            pitch: 60,
            duration: 0.6,
            preset: PitchedPreset::Standard,
        }
    }
}
impl Designer {
    pub fn focus(&mut self, song: &Song, track: Option<u8>) {
        self.track = track;
        self.target = song
            .tracks
            .iter()
            .find(|t| Some(t.id) == track)
            .map_or(song.selected_instrument, |t| t.instrument_id);
    }

    fn track_picker(&mut self, ui: &mut egui::Ui, song: &Song, action: &mut Action) {
        let tracks = || {
            song.tracks.iter().filter(|t| {
                song.instrument(t.instrument_id)
                    .is_some_and(|i| i.drum_map.is_empty())
            })
        };
        if !tracks().any(|t| Some(t.id) == self.track) {
            self.track = tracks()
                .find(|t| t.instrument_id == self.target)
                .or_else(|| tracks().next())
                .map(|t| t.id);
        }
        let Some(selected) = tracks().find(|t| Some(t.id) == self.track) else {
            ui.weak("Add a non-kit track in Mixer to preview a sequence.");
            return;
        };
        let label = |t: &SongTrack| {
            format!(
                "{} · {}",
                t.id,
                song.instrument(t.instrument_id).unwrap().label()
            )
        };
        ui.horizontal_wrapped(|ui| {
            if ui.button("▶ Track").clicked() {
                *action = Action::DesignTrack(selected.id);
            }
            egui::ComboBox::from_id_salt("sound-track")
                .selected_text(label(selected))
                .show_ui(ui, |ui| {
                    for t in tracks() {
                        if ui
                            .selectable_value(&mut self.track, Some(t.id), label(t))
                            .clicked()
                        {
                            *action = Action::DesignTrack(t.id);
                        }
                    }
                });
            ui.weak("Play these notes with the selected synth. Song routing stays unchanged.");
        });
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        song: &Song,
        patches: &mut [(u8, SynthSettings)],
        action: &mut Action,
    ) -> Result<(), String> {
        let eligible = |i: &&crate::instrument::Instrument| i.drum_map.is_empty();
        if !song
            .instruments
            .iter()
            .filter(eligible)
            .any(|i| i.id == self.target)
        {
            self.target = song
                .instruments
                .iter()
                .find(eligible)
                .ok_or("Add a synth in Mixer to design a sound")?
                .id;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Session synth");
            for i in song.instruments.iter().filter(eligible) {
                ui.selectable_value(&mut self.target, i.id, i.label());
            }
        });
        self.track_picker(ui, song, action);
        let kind = song.instrument(self.target).unwrap().kind;
        let patch = &mut patches
            .iter_mut()
            .find(|(id, _)| *id == self.target)
            .unwrap()
            .1;

        panel(ui, "Sound library", |ui| {
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("factory")
                    .selected_text("Factory sounds")
                    .show_ui(ui, |ui| {
                        for p in synth_presets() {
                            if ui.selectable_label(p.settings == *patch, p.name).clicked() {
                                *patch = p.settings;
                            }
                        }
                    });
                if TrackRole::for_instrument(kind) != TrackRole::Percussion {
                    egui::ComboBox::from_id_salt("variation")
                        .selected_text(self.preset.name())
                        .show_ui(ui, |ui| {
                            for p in PRESETS {
                                ui.selectable_value(&mut self.preset, p, p.name());
                            }
                        });
                    if ui
                        .button(format!("Load for {}", kind.preset().name))
                        .clicked()
                    {
                        *patch = InstrumentSet::default()
                            .with_pitched_preset(self.preset)
                            .sound(kind, TrackRole::for_instrument(kind));
                    }
                }
            });
            ui.weak("Save a sound to reuse it in other songs or characters.");
        });
        ui.columns(2, |cols| {
            panel(&mut cols[0], "Oscillator", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (_, wave) in WAVEFORM_SHORTCUTS {
                        ui.selectable_value(&mut patch.waveform, wave, wave.name());
                    }
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    for mode in [
                        VoiceMode::Polyphonic,
                        VoiceMode::Monophonic,
                        VoiceMode::Legato,
                    ] {
                        ui.selectable_value(&mut patch.mode, mode, mode.name());
                    }
                });
                ui.add(
                    egui::Slider::new(
                        &mut patch.octave_shift,
                        config::MIN_OCTAVE_SHIFT..=config::MAX_OCTAVE_SHIFT,
                    )
                    .text("Octaves"),
                );
                ui.separator();
                ui.strong("Tone filter");
                let mut hz = match patch.filter {
                    ToneFilter::Off => 1500.,
                    ToneFilter::LowPass(f) | ToneFilter::HighPass(f) => f,
                };
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut patch.filter, ToneFilter::Off, "Off");
                    ui.selectable_value(&mut patch.filter, ToneFilter::LowPass(hz), "Low-pass");
                    ui.selectable_value(&mut patch.filter, ToneFilter::HighPass(hz), "High-pass");
                });
                if patch.filter != ToneFilter::Off {
                    ui.add(
                        egui::Slider::new(&mut hz, 20.0..=20000.0)
                            .logarithmic(true)
                            .suffix(" Hz"),
                    );
                    patch.filter = if matches!(patch.filter, ToneFilter::LowPass(_)) {
                        ToneFilter::LowPass(hz)
                    } else {
                        ToneFilter::HighPass(hz)
                    };
                }
            });
            panel(&mut cols[1], "Envelope", |ui| {
                let e = patch.env;
                let (mut a, mut d, mut s, mut r) = (
                    e.attack_sec(),
                    e.decay_sec(),
                    e.sustain_level(),
                    e.release_sec(),
                );
                for (v, max, name) in [
                    (&mut a, config::MAX_ATTACK_SEC, "Attack"),
                    (&mut d, config::MAX_DECAY_SEC, "Decay"),
                    (&mut s, 1.0, "Sustain"),
                    (&mut r, config::MAX_RELEASE_SEC, "Release"),
                ] {
                    ui.add(egui::Slider::new(v, 0.0..=max).max_decimals(3).text(name));
                }
                patch.env = Adsr::new(a, d, s, r);
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 80.),
                    egui::Sense::hover(),
                );
                let bounds = rect.shrink(6.);
                ui.painter()
                    .rect_filled(rect, 5., egui::Color32::from_gray(20));
                let end = a + d + 0.4;
                let path =
                    [(0., 0.), (a, 1.), (a + d, s), (end, s), (end + r, 0.)].map(|(x, y)| {
                        egui::pos2(
                            bounds.left() + bounds.width() * (x / (end + r)) as f32,
                            bounds.bottom() - bounds.height() * y as f32,
                        )
                    });
                ui.painter().line(path.to_vec(), (2., ACCENT));
            });
        });
        panel(ui, "Level & audition", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::Slider::new(&mut patch.amplitude, 0.0..=config::MAX_SYNTH_AMPLITUDE)
                        .text("Amplitude")
                        .max_decimals(3),
                );
                ui.label(format!(
                    "{:+.1} dB vs default",
                    20. * (patch.amplitude / config::LIVE_NOTE_AMPLITUDE).log10()
                ));
                if ui
                    .button("Match piano")
                    .on_hover_text("Match RMS over the selected note and release")
                    .clicked()
                {
                    let reference = InstrumentKind::Piano.preset().settings;
                    let target = energy(reference, self.pitch, self.duration);
                    let mut full = *patch;
                    full.amplitude = 1.;
                    let measured = energy(full, self.pitch, self.duration);
                    if measured > 0.0 {
                        let gain = (target / measured).sqrt();
                        patch.amplitude = gain.min(config::MAX_SYNTH_AMPLITUDE);
                        *action = Action::Message(
                            if gain > config::MAX_SYNTH_AMPLITUDE {
                                "Matched as closely as the level limit allows"
                            } else {
                                "Matched to piano at the selected pitch and duration"
                            }
                            .into(),
                        );
                    } else {
                        *action = Action::Message("No signal to match".into());
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("MIDI");
                ui.add(egui::DragValue::new(&mut self.pitch).range(0..=127));
                ui.label(pitch_name(self.pitch));
                ui.add(egui::Slider::new(&mut self.duration, 0.05..=3.).suffix(" s"));
                if ui.button("▶ Sound").clicked() {
                    *action = Action::DesignNote(self.pitch, self.duration);
                }
                if ui.button("▶ Piano").clicked() {
                    *action = Action::Note(
                        InstrumentKind::Piano.preset().settings,
                        self.pitch,
                        1.,
                        self.duration,
                    );
                }
            });
        });
        Ok(())
    }
}
fn energy(settings: SynthSettings, key: u8, duration: f64) -> f64 {
    let rate = config::LIVE_SAMPLE_RATE;
    let mut preview = Preview::note(settings, key, 1., duration, rate);
    (0..((duration + settings.env.release_sec()) * f64::from(rate)) as usize)
        .map(|_| f64::from(preview.next()).powi(2))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_patch_round_trips_and_rejected_edit_preserves_it() {
        let file = std::env::temp_dir().join(format!("studio-sounds-{}.json", std::process::id()));
        let path = file.to_str().unwrap();
        let mut patch = InstrumentKind::Lead.preset().settings;
        patch.filter = ToneFilter::LowPass(850.);
        save(path, "Velvet", patch).unwrap();
        let mut invalid = patch;
        invalid.filter = ToneFilter::HighPass(-4.);
        assert!(save(path, "Velvet", invalid).is_err());
        assert_eq!(read(path).unwrap()["Velvet"], patch);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn filter_controls_change_the_audible_signal() {
        let mut p = InstrumentKind::Keys.preset().settings;
        let original = energy(p, 69, 0.25);
        p.filter = ToneFilter::HighPass(3000.);
        assert!(energy(p, 69, 0.25) < original * 0.1);
        p.filter = ToneFilter::LowPass(80.);
        assert!(energy(p, 69, 0.25) < original * 0.1);
    }
}
