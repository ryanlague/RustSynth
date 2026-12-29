//! Own the output stream and exchange scheduled changes with the audio callback.
use super::renderer::{EngineChange, Renderer};
use crate::status::StatusFeed;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use engine::{
    instrument_set::InstrumentSet, live_engine::LiveEngine, mixer::MixerConfig, song::Song,
};
use std::{
    error::Error,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    time::Instant,
};

pub(super) struct AudioPlayer {
    instruments: InstrumentSet,
    stream: cpal::Stream,
    changes: SyncSender<EngineChange>,
    confirmations: Receiver<Option<Box<LiveEngine>>>,
    channels: usize,
    sample_rate: u32,
}

impl AudioPlayer {
    pub(super) fn new(
        instruments: InstrumentSet,
        status: StatusFeed,
    ) -> Result<Self, Box<dyn Error>> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("No default audio output device is available")?;
        let supported = device.default_output_config()?;
        let sample_rate = supported.sample_rate();
        let channels = usize::from(supported.channels());
        let (changes, incoming) = sync_channel(1);
        let (completed, confirmations) = sync_channel(1);
        let mut renderer =
            Renderer::new(channels, sample_rate, incoming, completed, status.clone());
        if supported.sample_format() != cpal::SampleFormat::F32 {
            return Err(format!(
                "Unsupported output sample format: {}",
                supported.sample_format()
            )
            .into());
        }
        let output_name = device
            .description()
            .map(|description| description.name().to_owned())
            .unwrap_or_else(|_| "default device".into());
        let backend = host.id().name();
        let mut last_error_report = None;
        let mut errors_since_report = 0_u64;
        let stream = device.build_output_stream(
            supported.into(),
            move |output: &mut [f32], info: &cpal::OutputCallbackInfo| {
                renderer.render(output, info.timestamp().playback.as_nanos());
            },
            move |error| {
                status.audio_error();
                errors_since_report += 1;
                let now = Instant::now();
                if last_error_report.is_none_or(|last| now.duration_since(last) >= crate::config::AUDIO_ERROR_INTERVAL) {
                    log::warn!("Audio stream errors since last report: {errors_since_report}. Latest: {error}");
                    last_error_report = Some(now);
                    errors_since_report = 0;
                }
            },
            None,
        )?;
        stream.play()?;
        log::info!(
            "Audio stream started on {output_name} ({backend}, {sample_rate} Hz, {channels} channels)."
        );
        Ok(Self {
            instruments,
            stream,
            changes,
            confirmations,
            channels,
            sample_rate,
        })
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
        (self.stream.now().as_nanos() / 1000) as u64
    }
}
