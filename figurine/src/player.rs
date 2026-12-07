use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rust_synth_engine::{
    live_engine::{LiveEngine, LoopMonitor},
    mixer::MixerConfig,
    project::Project,
    synth_event::SynthEvent,
};
use std::{
    error::Error,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const WAITING: u64 = u64::MAX;

pub(crate) struct PreparedPlayer {
    stream: cpal::Stream,
    changes: SyncSender<(u64, Box<LiveEngine>)>,
    retired: Receiver<Box<LiveEngine>>,
    channels: usize,
    deadline: Arc<AtomicU64>,
    first_frame: Arc<AtomicU64>,
    applied: Arc<AtomicU64>,
    pub(crate) sample_rate: u32,
}

impl PreparedPlayer {
    pub(crate) fn new(project: &Project, tracks: Option<&[u8]>) -> Result<Self, Box<dyn Error>> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("No default audio output device is available")?;
        let supported = device.default_output_config()?;
        let sample_rate = supported.sample_rate();
        let channels = usize::from(supported.channels());
        let mut engine = Self::engine(project, tracks, sample_rate, channels)?;
        let (changes, incoming) = sync_channel::<(u64, Box<LiveEngine>)>(1);
        let (retire, retired) = sync_channel(1);
        let mut pending = None;
        let deadline = Arc::new(AtomicU64::new(WAITING));
        let first_frame = Arc::new(AtomicU64::new(WAITING));
        let target = deadline.clone();
        let applied = Arc::new(AtomicU64::new(WAITING));
        let switched = applied.clone();
        let onset = first_frame.clone();
        let settings = project.settings;
        let mut playing = false;
        if supported.sample_format() != cpal::SampleFormat::F32 {
            return Err(format!(
                "Unsupported output sample format: {}",
                supported.sample_format()
            )
            .into());
        }
        let stream = device.build_output_stream(
            supported.into(),
            move |output: &mut [f32], info: &cpal::OutputCallbackInfo| {
                if pending.is_none() {
                    pending = incoming.try_recv().ok();
                }
                let playback_ns = info.timestamp().playback.as_nanos();
                let switch_frame = pending.as_ref().map(|(time, _)| {
                    ((u128::from(*time) * 1000).saturating_sub(playback_ns)
                        * u128::from(sample_rate))
                    .div_ceil(1_000_000_000)
                });
                let mut skip = 0;
                if !playing {
                    output.fill(0.0);
                    let start = target.load(Ordering::Acquire);
                    if start == WAITING {
                        return;
                    }
                    let playback_ns = info.timestamp().playback.as_nanos();
                    let remaining_ns = (u128::from(start) * 1000).saturating_sub(playback_ns);
                    let frames = (remaining_ns * u128::from(sample_rate)).div_ceil(1_000_000_000);
                    if frames >= (output.len() / channels) as u128 {
                        return;
                    }
                    skip = frames as usize * channels;
                    engine.handle(SynthEvent::PlayLoop(settings));
                    playing = true;
                    onset.store(
                        ((playback_ns + frames * 1_000_000_000 / u128::from(sample_rate)) / 1000)
                            as u64,
                        Ordering::Release,
                    );
                }
                for (i, frame) in output[skip..].chunks_exact_mut(channels).enumerate() {
                    if switch_frame == Some((i + skip / channels) as u128)
                        && let Some((time, mut next)) = pending.take()
                    {
                        next.inherit_playing_voices(&mut engine);
                        let old = std::mem::replace(&mut engine, next);
                        let _ = retire.try_send(old);
                        switched.store(time, Ordering::Release);
                    }
                    engine.next_frame(frame);
                }
            },
            |error| eprintln!("Audio stream error: {error}"),
            None,
        )?;
        stream.play()?;
        Ok(Self {
            stream,
            changes,
            retired,
            channels,
            deadline,
            first_frame,
            applied,
            sample_rate,
        })
    }

    fn engine(
        project: &Project,
        tracks: Option<&[u8]>,
        sample_rate: u32,
        channels: usize,
    ) -> Result<Box<LiveEngine>, Box<dyn Error>> {
        let monitor = LoopMonitor::default();
        let mut engine = match tracks {
            Some(ids) => project.prepare_tracks(ids, sample_rate, monitor)?,
            None => project.prepare(sample_rate, monitor),
        };
        engine.configure_outputs(channels, MixerConfig::for_device(channels))?;

        Ok(engine)
    }

    pub(crate) fn prepare_part(
        &self,
        project: &Project,
        tracks: &[u8],
    ) -> Result<Box<LiveEngine>, Box<dyn Error>> {
        Self::engine(project, Some(tracks), self.sample_rate, self.channels)
    }

    pub(crate) fn switch_at(&self, time: u64, next: Box<LiveEngine>) -> Result<(), Box<dyn Error>> {
        while self.retired.try_recv().is_ok() {}
        self.changes
            .try_send((time, next))
            .map_err(|_| "Audio assignment queue unavailable".into())
    }

    pub(crate) fn applied(&self, time: u64) -> bool {
        self.applied.load(Ordering::Acquire) == time
    }

    pub(crate) fn now_us(&self) -> u64 {
        (self.stream.now().as_nanos() / 1000) as u64
    }
    pub(crate) fn play_at(&self, time_us: u64) {
        self.deadline.store(time_us, Ordering::Release);
    }
    pub(crate) fn confirm_start(&self) -> Result<u64, Box<dyn Error>> {
        let timeout = Instant::now() + Duration::from_secs(5);
        loop {
            let onset = self.first_frame.load(Ordering::Acquire);
            if onset != WAITING {
                return Ok(onset);
            }
            if Instant::now() >= timeout {
                return Err("Audio callback missed scheduled start".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
