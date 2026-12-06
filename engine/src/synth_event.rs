use crate::live_engine::{Instrument, LoopTrack, SynthSettings};
use crate::looper::LoopSettings;
use crate::waveform::Waveform;

pub enum SynthEvent {
    SetMixer(
        Box<crate::mixer::Mixer>,
        std::sync::mpsc::SyncSender<Box<crate::mixer::Mixer>>,
    ),
    ResetMixerMeters,
    ClearVoiceWarning,
    ClearAudioError,
    Snapshot(
        Box<crate::project::Project>,
        std::sync::mpsc::SyncSender<Result<Box<crate::project::Project>, String>>,
    ),
    ReplaceEngine(
        Box<crate::live_engine::LiveEngine>,
        std::sync::mpsc::SyncSender<Box<crate::live_engine::LiveEngine>>,
    ),
    ConfigureInput {
        id: crate::input::InputId,
        kind: crate::input::InputKind,
    },
    RemoveInput(crate::input::InputId),
    EditSynth {
        id: u8,
        settings: SynthSettings,
    },
    NoteRoute {
        input: crate::input::InputId,
        synth_id: u8,
        enabled: bool,
    },
    TrackInput {
        id: u8,
        input: Option<crate::input::InputId>,
    },
    On {
        input: crate::input::InputId,
        id: u8,
        pitch: u8,
    },
    AddSynth(Box<Instrument>),
    SelectSynth(u8),
    TrackSynth {
        id: u8,
        synth_id: u8,
    },
    Off {
        input: crate::input::InputId,
        id: u8,
    },
    AllOff,
    PlayLoop(LoopSettings),
    ArmTrack(u8),
    AddTrack(Box<LoopTrack>),
    DeleteTrack(u8),
    SoloTrack {
        id: u8,
        solo: bool,
    },
    MuteTrack {
        id: u8,
        muted: bool,
    },
    TrackVolume {
        id: u8,
        volume: f32,
    },
    SetBpm(f64),
    StopLoop,
    SetClick(bool),
    SoloClick(bool),
    Shutdown,
    SetWaveform(Waveform),
}
