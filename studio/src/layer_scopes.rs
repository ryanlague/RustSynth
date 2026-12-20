//! Studio-only histories. The UI owns registration and allocation. Audio takes
//! a single nonblocking lock per buffer and adds all voices to the same frame.
use crate::{config::MAX_OSCILLATORS, scope_ui::ScopeView};
use eframe::egui;
use rust_synth_engine::oscillator::{LayerTap, OscillatorBank};
use std::sync::{Arc, Mutex, MutexGuard};

type Frame = [f32; MAX_OSCILLATORS];
const WINDOW: usize = 384;
const HISTORY: usize = WINDOW * 4;

#[derive(Clone, Default)]
pub(crate) struct LayerScopes(Arc<Mutex<Vec<Panel>>>);

struct Panel {
    // Preview instruments can appear on several tracks. Mixer cards have a unique ID.
    source: Option<u8>,
    bank: OscillatorBank,
    pass: u64,
    history: Vec<Frame>,
    next: usize,
    frame: Frame,
}

impl Panel {
    fn new(source: Option<u8>, bank: OscillatorBank, pass: u64) -> Self {
        Self {
            source,
            bank,
            pass,
            history: vec![[0.; MAX_OSCILLATORS]; HISTORY],
            next: 0,
            frame: Frame::default(),
        }
    }

    fn advance(&mut self) {
        self.history[self.next] = std::mem::take(&mut self.frame);
        self.next = (self.next + 1) % HISTORY;
    }

    fn snapshot(&self, layer: usize, out: &mut [f32; WINDOW]) {
        // Align each trace at its latest rising zero crossing with a full window.
        let at = |i: usize| self.history[(self.next + i) % HISTORY][layer];
        let last = HISTORY - WINDOW;
        let start = (1..=last)
            .rev()
            .find(|&i| at(i - 1) <= 0. && at(i) > 0.)
            .unwrap_or(last);
        for (i, sample) in out.iter_mut().enumerate() {
            *sample = at(start + i);
        }
    }
}

impl LayerScopes {
    pub fn snapshot(&self, pass: u64, source: Option<u8>, bank: OscillatorBank) -> Traces {
        let mut traces = Traces(vec![[0.; WINDOW]; bank.active().len()]);
        let mut panels = self.0.lock().unwrap();
        let panel = match panels.iter_mut().find(|p| p.source == source) {
            Some(panel) => panel,
            None => {
                panels.push(Panel::new(source, bank, pass));
                return traces;
            }
        };
        panel.pass = pass;
        // Continuous edits should keep scrolling. Discard old audio when a
        // row is replaced, removed or silenced by a monitoring change.
        let old = panel.bank.active();
        let new = bank.active();
        if old.len() != new.len()
            || old
                .iter()
                .zip(new)
                .any(|(a, b)| a.waveform != b.waveform || a.preview_muted != b.preview_muted)
        {
            panel.history.fill(Frame::default());
        }
        panel.bank = bank;
        for (i, out) in traces.0.iter_mut().enumerate() {
            panel.snapshot(i, out);
        }
        traces
    }

    pub fn finish_pass(&self, pass: u64) {
        self.0.lock().unwrap().retain(|p| p.pass == pass);
    }

    pub fn capture(&self) -> Option<Capture<'_>> {
        let panels = self.0.try_lock().ok()?;
        let preview = panels.first()?.source.is_none();
        Some(Capture {
            panels,
            preview,
            source: 0,
            gain: 0.,
        })
    }
}

pub(crate) struct Traces(Vec<[f32; WINDOW]>);
// Use a single linear gain for the whole trace to preserve its shape.
// Partial compensation keeps changes in note strength and decay visible.
fn display_gain(samples: &[f32], auto_zoom: bool) -> f32 {
    if !auto_zoom {
        return 10.;
    }
    let peak = samples.iter().map(|v| v.abs()).fold(0.0_f32, f32::max);
    if peak == 0. || !peak.is_finite() {
        return 1.;
    }
    let target = 0.95 * (peak / 0.1).min(1.).powf(0.25);
    (target / peak).min(500.)
}

impl Traces {
    const HEIGHT: f32 = 64.;
    pub const ROW_HEIGHT: f32 = Self::HEIGHT + 6.;

    pub const COMPACT_HEIGHT: f32 = 50.;

    pub fn show(
        &self,
        ui: &mut egui::Ui,
        index: usize,
        auto_zoom: bool,
        color: egui::Color32,
        compact: bool,
    ) {
        let height = if compact {
            Self::COMPACT_HEIGHT - 6.
        } else {
            Self::HEIGHT
        };
        let samples = self.0.get(index).map_or(&[][..], |a| a.as_slice());
        egui::Frame::new()
            .fill(egui::Color32::from_rgb(17, 22, 27))
            .corner_radius(4.)
            .inner_margin(3.)
            .show(ui, |ui| {
                ui.visuals_mut().selection.bg_fill = color;
                let gain = display_gain(samples, auto_zoom);
                ScopeView::new(gain, height)
                    .show(ui, samples)
                    .on_hover_text(format!(
                        "Live signal before the synth filter · Display gain {gain:.1}×"
                    ));
            });
    }
}

pub(crate) struct Capture<'a> {
    panels: MutexGuard<'a, Vec<Panel>>,
    pub preview: bool,
    source: u8,
    gain: f64,
}

impl Capture<'_> {
    pub fn advance(&mut self) {
        for panel in self.panels.iter_mut() {
            panel.advance();
        }
    }
}

impl LayerTap for Capture<'_> {
    fn source(&mut self, id: u8, gain: f64) {
        self.source = id;
        self.gain = gain;
    }

    fn voice(&mut self, bank: &OscillatorBank, samples: &[f64], gain: f64) {
        let Some(panel) = self.panels.iter_mut().find(|p| match p.source {
            Some(id) => id == self.source,
            None => p.bank.active() == bank.active() && p.bank.mix == bank.mix,
        }) else {
            return;
        };
        let gain = gain * self.gain;
        for (sum, sample) in panel.frame.iter_mut().zip(samples) {
            *sum += (sample * gain) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        editor::{Preview, PreviewMix},
        looper::Velocity,
        presets::InstrumentKind,
        waveform::Waveform,
    };
    use rust_synth_engine::{oscillator::OscillatorSettings, storage::songs};

    fn patch() -> crate::live_engine::SynthSettings {
        let mut sound = InstrumentKind::Piano.preset().settings;
        // Per-layer taps measure the dry signal before shared effects.
        sound.body_resonance = 0;
        sound.oscillators = OscillatorBank::from(Waveform::Sine);
        sound
            .oscillators
            .add(OscillatorSettings {
                harmonic: 2,
                level: 50.,
                damping: 3.,
                ..Default::default()
            })
            .unwrap();
        sound
    }

    #[test]
    fn zoom_reveals_quiet_layers_and_preserves_decay() {
        let height =
            |peak: f32| peak * display_gain(&[0., -peak, peak / 2.], true) * Traces::HEIGHT * 0.9;
        assert_eq!(height(0.), 0.);
        assert!(height(0.001) > 15.);
        assert!(height(0.01) > height(0.001));
        assert!(height(0.5) < Traces::HEIGHT);
        assert_eq!(display_gain(&[0.001], false), display_gain(&[0.1], false));
    }

    #[test]
    fn captured_note_matches_audio_and_muted_layers_go_flat() {
        let scopes = LayerScopes::default();
        let mut sound = patch();
        let start = || {
            let mut mix = PreviewMix::default();
            mix.replace(Some(Preview::design(
                sound,
                60,
                Velocity::default(),
                1.,
                44100,
                Some(0),
            )));
            mix
        };
        let mut mix = start();
        let mut reference = start();
        scopes.snapshot(1, None, sound.oscillators);
        {
            let mut tap = scopes.capture().unwrap();
            for _ in 0..HISTORY {
                let output = mix.render(&mut tap).unwrap();
                assert_eq!(Some(output), reference.next());
                let frame = tap.panels[0].frame;
                assert!((output - (frame[0] + frame[1])).abs() < 1e-7);
                tap.advance();
            }
        }
        let traces = scopes.snapshot(2, None, sound.oscillators);
        for trace in &traces.0 {
            assert!(trace[0] > 0. && trace[1] > trace[0]);
            assert!(trace.iter().any(|s| *s < -0.001));
        }
        sound.oscillators.active_mut()[1].level = 30.;
        assert_eq!(scopes.snapshot(3, None, sound.oscillators).0, traces.0);
        sound.oscillators.active_mut()[1].preview_muted = true;
        mix.update_sounds(&[], sound);
        assert_eq!(
            scopes.snapshot(4, None, sound.oscillators).0[1],
            [0.; WINDOW]
        );
        {
            let mut tap = scopes.capture().unwrap();
            for _ in 0..HISTORY {
                mix.render(&mut tap);
                tap.advance();
            }
        }
        let traces = scopes.snapshot(5, None, sound.oscillators);
        assert!(traces.0[0].iter().any(|s| s.abs() > 0.001));
        assert_eq!(traces.0[1], [0.; WINDOW]);
    }

    #[test]
    fn track_preview_captures_the_designed_sound_without_changing_playback() {
        let song = songs::get("fur_elise").unwrap();
        let sound = patch();
        let start = || {
            let mut mix = PreviewMix::default();
            mix.replace(Some(
                Preview::design_track(&song, 1, sound, 44100, 0.).unwrap(),
            ));
            mix
        };
        let mut reference = start();
        let mut mix = start();
        let scopes = LayerScopes::default();
        scopes.snapshot(1, None, sound.oscillators);
        let mut tap = scopes.capture().unwrap();
        let mut heard = false;
        for _ in 0..44100 {
            assert_eq!(mix.render(&mut tap), reference.next());
            heard |= tap.panels[0].frame[1].abs() > 0.0001;
            tap.advance();
        }
        assert!(heard);
    }

    #[test]
    fn mixer_cards_sum_voices_separately_and_drop_hidden_histories() {
        let scopes = LayerScopes::default();
        let bank = patch().oscillators;
        scopes.snapshot(1, Some(1), bank);
        scopes.snapshot(1, Some(2), bank);
        {
            let mut tap = scopes.capture().unwrap();
            assert!(!tap.preview);
            tap.source(2, 0.5);
            tap.voice(&bank, &[1., -0.5], 0.5);
            tap.voice(&bank, &[1., 0.5], 0.5);
            tap.advance();
        }
        let first = scopes.snapshot(2, Some(1), bank);
        let second = scopes.snapshot(2, Some(2), bank);
        assert_eq!(first.0[0][WINDOW - 1], 0.);
        assert_eq!(second.0[0][WINDOW - 1], 0.5);
        assert_eq!(second.0[1][WINDOW - 1], 0.);
        scopes.finish_pass(3);
        assert!(scopes.capture().is_none());
    }
}
