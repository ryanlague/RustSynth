mod expression;
use super::*;
use crate::{
    synth::{ToneFilter, VoiceMode},
    synth_ui::{LayerMonitor, envelope, knob, oscillators},
};
use engine::constants::MIDI_MAX_PITCH;
use storage::sounds::Patches;
#[cfg(test)]
use storage::sounds::{patches, save};
pub(super) struct Designer {
    pub scopes: Option<crate::layer_scopes::LayerScopes>,
    pub library: Patches,
    pub references: changes::References,

    pub monitor: LayerMonitor,
    pub linked_preview: bool,
    pub target: u8,
    pub track: Option<u8>,
    pub step: usize,
    pub playing: Option<usize>,
    pitch: u8,
    velocity: Velocity,
    duration: f64,
}
impl Default for Designer {
    fn default() -> Self {
        Self {
            library: Patches::new(),
            references: Default::default(),
            scopes: None,

            monitor: LayerMonitor::default(),
            linked_preview: false,
            target: 0,
            track: None,
            step: 0,
            playing: None,
            pitch: 60,
            velocity: Velocity::default(),
            duration: 0.6,
        }
    }
}
impl Designer {
    fn audition(&self, step: Option<usize>) -> Action {
        Action::Audition {
            pitch: self.pitch,
            velocity: self.velocity,
            duration: self.duration,
            step,
        }
    }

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
        let old_target = self.target;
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

        let previous = patch.oscillators;
        panel(ui, "Sound library", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Sound for {}", kind.preset().name));
                sound_picker::mixer(ui, patch, &self.library);
            });
            if let Some((name, saved)) = self.references.resolve(
                changes::Target::Mixer(self.target),
                patch,
                &self.library,
                &kind.preset().name,
            ) && changes::show(ui, name, patch, &saved)
            {
                self.monitor = Default::default();
            }
        });
        if previous != patch.oscillators || old_target != self.target {
            self.monitor = Default::default();
        }
        self.controls(ui, patch, action, true);
        Ok(())
    }
    pub fn controls(
        &mut self,
        ui: &mut egui::Ui,
        patch: &mut SynthSettings,
        action: &mut Action,
        monitor: bool,
    ) {
        ui.add_space(7.);
        crate::theme::panel(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            oscillators(
                ui,
                patch,
                monitor.then_some(&mut self.monitor),
                self.scopes.as_ref(),
                None,
            );
        });
        ui.columns(2, |cols| {
            panel(&mut cols[0], "Shared voice", |ui| {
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
                    .text("Patch octave"),
                );
                ui.separator();
                let mut hz = match patch.filter {
                    ToneFilter::Off => 1500.,
                    ToneFilter::LowPass(f) | ToneFilter::HighPass(f) => f,
                };
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Tone filter");
                    ui.selectable_value(&mut patch.filter, ToneFilter::Off, "Off");
                    ui.selectable_value(&mut patch.filter, ToneFilter::LowPass(hz), "Low-pass");
                    ui.selectable_value(&mut patch.filter, ToneFilter::HighPass(hz), "High-pass");
                });
                ui.horizontal(|ui| {
                    if patch.filter != ToneFilter::Off {
                        knob::cutoff(ui, &mut hz);
                        patch.filter = if matches!(patch.filter, ToneFilter::LowPass(_)) {
                            ToneFilter::LowPass(hz)
                        } else {
                            ToneFilter::HighPass(hz)
                        };
                    }
                    knob::body(ui, &mut patch.body_resonance);
                });
            });
            panel(&mut cols[1], "Envelope", |ui| {
                ui.horizontal(|ui| envelope::mode(ui, &mut patch.env));
                let highlight = envelope::sliders(ui, &mut patch.env);
                envelope::graph(ui, &mut patch.env, highlight);
            })
            .on_hover_text(envelope::HELP);
        });
        if monitor {
            panel(ui, "Vocal articulation", |ui| {
                expression::vocal(
                    ui,
                    &mut patch.formants,
                    &mut patch.phrase,
                    &mut self.step,
                    self.playing,
                );
                if patch.phrase.is_some() {
                    ui.horizontal(|ui| {
                        if ui.button("▶ Step").clicked() {
                            *action = self.audition(Some(self.step));
                        }
                        if ui.button("▶ Phrase").clicked() {
                            *action = self.audition(None);
                        }
                    });
                }
            });
            panel(ui, "Pitch", |ui| {
                expression::pitch(ui, &mut patch.oscillators.mix.pitch)
            });
        }
        panel(ui, "Level & audition", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.horizontal(|ui| knob::amplitude(ui, &mut patch.amplitude));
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
                    let target = energy(reference, self.pitch, self.velocity, self.duration);
                    let mut full = *patch;
                    full.amplitude = 1.;
                    let measured = energy(full, self.pitch, self.velocity, self.duration);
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
                ui.add(egui::DragValue::new(&mut self.pitch).range(0..=MIDI_MAX_PITCH));
                ui.label(pitch_name(self.pitch));
                let mut velocity = self.velocity.value();
                if ui
                    .add(egui::Slider::new(&mut velocity, 1..=Velocity::MAX).text("Velocity"))
                    .changed()
                {
                    self.velocity = Velocity::new(velocity).expect("slider range");
                }
                ui.add(egui::Slider::new(&mut self.duration, 0.05..=3.).suffix(" s"));
                if ui
                    .button(if monitor && patch.phrase.is_some() {
                        "▶ Step"
                    } else {
                        "▶ Sound"
                    })
                    .clicked()
                {
                    *action = self.audition(Some(self.step));
                }
                if ui.button("▶ Piano").clicked() {
                    *action = Action::note(
                        InstrumentKind::Piano.preset().settings,
                        self.pitch,
                        1.,
                        self.velocity,
                        self.duration,
                    );
                }
            });
        });
    }
}

fn energy(settings: SynthSettings, key: u8, velocity: Velocity, duration: f64) -> f64 {
    let rate = config::LIVE_SAMPLE_RATE;
    let mut preview = Preview::note(settings, key, 1., velocity, duration, rate);
    (0..((duration + settings.env.release_sec()) * f64::from(rate)) as usize)
        .map(|_| f64::from(preview.next()).powi(2))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{Articulation, Consonant, Formants};
    #[test]
    fn saved_patch_round_trips_and_rejected_edit_preserves_it() {
        let file = std::env::temp_dir().join(format!("studio-sounds-{}", std::process::id()));
        let path = file.to_str().unwrap();
        let mut patch = InstrumentKind::Lead.preset().settings;
        patch.filter = ToneFilter::LowPass(850.);
        patch.oscillators.mix.pitch.vibrato_cents = 17;
        patch.oscillators.mix.pitch.scoop_cents = 62;
        patch.formants = Some(Formants {
            articulation: Some(Articulation {
                consonant: Consonant::B,
                transition_ms: 60,
            }),
            ..Default::default()
        });
        patch.phrase = Some(engine::phrase::Phrase::new(
            engine::syllable::Syllable::from_formants(patch.formants.unwrap()),
        ));
        patch.env = patch.env.with_second_decay(crate::envelope::SecondDecay {
            enabled: true,
            start_level: 0.95,
            duration_sec: 4.,
        });
        patch
            .oscillators
            .add(engine::oscillator::OscillatorSettings {
                waveform: crate::waveform::Waveform::Triangle,
                level: 41.,
                octave: -1,
                detune_cents: 9,
                key_track_db_per_octave: -1.5,
                ..Default::default()
            })
            .unwrap();
        let library = save(path, "Velvet", patch).unwrap();
        assert_eq!(library, patches(path).unwrap());
        patch.amplitude = 0.5;
        let updated = save(path, "Velvet", patch).unwrap();
        assert_eq!(updated, patches(path).unwrap());
        assert_eq!(updated.len(), 1);
        let mut invalid = patch;
        invalid.filter = ToneFilter::HighPass(-4.);
        assert!(save(path, "Velvet", invalid).is_err());
        assert_eq!(patches(path).unwrap()["Velvet"], patch);
        std::fs::remove_file(file.join("velvet.json.bak")).unwrap();
        std::fs::remove_file(file.join("velvet.json")).unwrap();
        std::fs::remove_dir(file).unwrap();
    }
    #[test]
    fn filter_controls_change_the_audible_signal() {
        let mut p = InstrumentKind::Keys.preset().settings;
        let original = energy(p, 69, Velocity::default(), 0.25);
        p.filter = ToneFilter::HighPass(3000.);
        assert!(energy(p, 69, Velocity::default(), 0.25) < original * 0.1);
        p.filter = ToneFilter::LowPass(80.);
        assert!(energy(p, 69, Velocity::default(), 0.25) < original * 0.1);
    }
}
