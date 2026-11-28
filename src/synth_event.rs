use crate::envelope::Adsr;
use crate::live_engine::{Instrument, LoopTrack, SynthSettings};
use crate::looper::LoopSettings;
use crate::synth::VoiceMode;
use crate::waveform::Waveform;

pub(crate) enum SynthEvent {
    Snapshot(
        Box<crate::project::Project>,
        std::sync::mpsc::SyncSender<Result<Box<crate::project::Project>, String>>,
    ),
    ReplaceEngine(
        Box<crate::live_engine::LiveEngine>,
        std::sync::mpsc::SyncSender<Box<crate::live_engine::LiveEngine>>,
    ),
    On {
        id: u8,
        pitch: u8,
    },
    AddSynth(Box<Instrument>),
    SelectSynth(u8),
    SetSynthSettings(SynthSettings),
    TrackSynth {
        id: u8,
        synth_id: u8,
    },
    Off(u8),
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
    Shutdown,
    SetWaveform(Waveform),
    SetEnvelope(Adsr),
    SetOctaveShift(i8),
    SetVoiceMode(VoiceMode),
}
