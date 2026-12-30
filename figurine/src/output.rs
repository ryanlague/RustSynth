//! A device supplies a playback clock and requests blocks of interleaved samples.
//! The rendering callback receives the first frame's playback time in nanoseconds.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{error::Error, sync::Arc};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub type Render = Box<dyn FnMut(&mut [f32], u128) + Send>;
pub type StreamError = Arc<dyn Fn() + Send + Sync>;
pub type OpenOutput = Arc<dyn Fn() -> Result<Box<dyn AudioOutput>> + Send + Sync>;

pub trait AudioOutput {
    fn channels(&self) -> usize;
    fn sample_rate(&self) -> u32;
    fn start(self: Box<Self>, render: Render, error: StreamError)
    -> Result<Box<dyn PlaybackClock>>;
}

/// Dropping the clock stops the device and releases its callback.
pub trait PlaybackClock {
    fn now_us(&self) -> u64;
}

pub struct Speakers {
    device: cpal::Device,
    config: cpal::SupportedStreamConfig,
}

impl Speakers {
    pub fn open() -> Result<Box<dyn AudioOutput>> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No default audio output device is available")?;
        let config = device.default_output_config()?;
        if config.sample_format() != cpal::SampleFormat::F32 {
            return Err(format!(
                "Unsupported output sample format: {}",
                config.sample_format()
            )
            .into());
        }
        Ok(Box::new(Self { device, config }))
    }
}

impl AudioOutput for Speakers {
    fn channels(&self) -> usize {
        usize::from(self.config.channels())
    }
    fn sample_rate(&self) -> u32 {
        self.config.sample_rate()
    }
    fn start(
        self: Box<Self>,
        mut render: Render,
        report: StreamError,
    ) -> Result<Box<dyn PlaybackClock>> {
        let output_name = self
            .device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_else(|_| "default device".into());
        let mut last_error_report = None;
        let mut errors_since_report = 0_u64;
        let stream = self.device.build_output_stream(
            self.config.config(),
            move |output: &mut [f32], info: &cpal::OutputCallbackInfo| {
                render(output, info.timestamp().playback.as_nanos());
            },
            move |error| {
                report();
                errors_since_report += 1;
                let now = std::time::Instant::now();
                if last_error_report.is_none_or(|last| {
                    now.duration_since(last) >= crate::config::AUDIO_ERROR_INTERVAL
                }) {
                    log::warn!(
                        "Audio stream errors since last report: {errors_since_report}. Latest: {error}"
                    );
                    errors_since_report = 0;
                    last_error_report = Some(now);
                }
            },
            None,
        )?;
        stream.play()?;
        log::info!(
            "Audio stream started on {output_name} ({}, {} Hz, {} channels).",
            cpal::default_host().id().name(),
            self.sample_rate(),
            self.channels()
        );
        Ok(Box::new(stream))
    }
}
impl PlaybackClock for cpal::Stream {
    fn now_us(&self) -> u64 {
        (self.now().as_nanos() / 1000) as u64
    }
}
