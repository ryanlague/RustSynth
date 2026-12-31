//! Own the output stream and exchange scheduled changes with the audio callback.
use super::renderer::{EngineChange, Renderer};
use crate::output::{AudioOutput, PlaybackClock};
use crate::status::StatusFeed;
use engine::{
    instrument_set::InstrumentSet, live_engine::LiveEngine, mixer::MixerConfig, song::Song,
};
use std::{
    error::Error,
    sync::Arc,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
};

pub(super) struct AudioPlayer {
    instruments: InstrumentSet,
    stream: Box<dyn PlaybackClock>,
    changes: SyncSender<EngineChange>,
    confirmations: Receiver<Option<Box<LiveEngine>>>,
    channels: usize,
    sample_rate: u32,
}

impl AudioPlayer {
    pub(super) fn new(
        instruments: InstrumentSet,
        status: StatusFeed,
        volume: &crate::volume::Volume,
        output: Box<dyn AudioOutput>,
    ) -> Result<Self, Box<dyn Error>> {
        // A leadership loss may supersede one scheduled change with a stop.
        const CAPACITY: usize = 2;
        let (changes, incoming) = sync_channel(CAPACITY);
        let (completed, confirmations) = sync_channel(CAPACITY);
        let channels = output.channels();
        let sample_rate = output.sample_rate();
        if channels == 0 || sample_rate == 0 {
            return Err("Invalid audio output configuration".into());
        }
        let mut renderer = Renderer::new(
            channels,
            sample_rate,
            incoming,
            completed,
            status.clone(),
            volume.ramp(sample_rate),
        );
        let stream = output.start(
            Box::new(move |output, start_ns| renderer.render(output, start_ns)),
            Arc::new(move || status.audio_error()),
        )?;
        Ok(Self {
            instruments,
            stream,
            changes,
            confirmations,
            channels,
            sample_rate,
        })
    }

    pub(super) fn set_instruments(&mut self, instruments: InstrumentSet) {
        self.instruments = instruments;
    }
    pub(super) fn prepare_part(
        &self,
        song: &Song,
        tracks: &[u8],
    ) -> Result<Box<LiveEngine>, Box<dyn Error>> {
        let mut engine = song.prepare_playback(tracks, self.sample_rate, self.instruments)?;
        engine.configure_outputs(self.channels, MixerConfig::for_device(self.channels))?;
        Ok(engine)
    }

    pub(super) fn switch_at(
        &self,
        time: u64,
        next: Option<Box<LiveEngine>>,
        keep_voices: bool,
    ) -> Result<(), Box<dyn Error>> {
        self.changes
            .try_send(EngineChange {
                time,
                engine: next,
                keep_voices,
            })
            .map_err(|_| "Audio assignment queue unavailable".into())
    }

    pub(super) fn take_confirmation(&self) -> Result<bool, Box<dyn Error>> {
        use std::sync::mpsc::TryRecvError;
        match self.confirmations.try_recv() {
            Ok(_) => Ok(true),
            Err(TryRecvError::Empty) => Ok(false),
            Err(TryRecvError::Disconnected) => Err("Audio callback disconnected".into()),
        }
    }

    pub(super) fn now_us(&self) -> u64 {
        self.stream.now_us()
    }
}
