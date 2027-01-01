use crate::{
    audio_output::AudioOutput,
    live_engine::{LiveEngine, LoopMonitor},
    oscilloscope::Oscilloscope,
    synth::VoiceMode,
    ui,
    waveform::Waveform,
};
use std::sync::mpsc;
pub(crate) fn play_live(
    waveform: Waveform,
    voice_mode: VoiceMode,
    startup: Option<(String, crate::song::Song)>,
    band: Option<engine::storage::bands::Lineup>,
) {
    let sample_rate = AudioOutput::default_sample_rate();
    let monitor = LoopMonitor::default();
    let engine = LiveEngine::new(waveform, voice_mode, sample_rate, monitor.clone());
    let env = engine.envelope();
    let (sender, receiver) = mpsc::channel();
    let scope = Oscilloscope::new(sample_rate);
    let output = AudioOutput::new(engine, receiver, scope.clone(), sample_rate);
    ui::run(
        sender,
        waveform,
        voice_mode,
        scope,
        env,
        (monitor, output),
        (startup, band),
    );
}
