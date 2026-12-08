use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rust_synth_engine::{
    instrument_set::InstrumentSet,
    live_engine::{LiveEngine, LoopMonitor},
    mixer::MixerConfig,
    song::Song,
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

// The first frame whose playback time reaches the scheduled deadline.
fn frame_at_deadline(deadline_us: u64, buffer_start_ns: u128, sample_rate: u32) -> u128 {
    let remaining_ns = (u128::from(deadline_us) * 1000).saturating_sub(buffer_start_ns);
    (remaining_ns * u128::from(sample_rate)).div_ceil(1_000_000_000)
}

/// A figurine's local sound identity, independent of its session player ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum PlayerPreset {
    Mellow,
    /// Square-wave leads and short noise hits.
    Chiptune,
    /// Bell-like plucks with a ringing decay.
    MusicBox,
    /// Bowed leads and pads with picked accompaniment.
    Strings,
    /// Sustained reedy leads and rounded bass.
    ReedOrgan,
    /// Short mallet strikes and pitched toms.
    Marimba,
}

impl PlayerPreset {
    pub(crate) fn instruments(self) -> InstrumentSet {
        match self {
            Self::Mellow => InstrumentSet::Mellow,
            Self::Chiptune => InstrumentSet::Chiptune,
            Self::MusicBox => InstrumentSet::MusicBox,
            Self::Strings => InstrumentSet::Strings,
            Self::ReedOrgan => InstrumentSet::ReedOrgan,
            Self::Marimba => InstrumentSet::Marimba,
        }
    }
}

struct EngineChange {
    time: u64,
    engine: Option<Box<LiveEngine>>,
    keep_voices: bool,
}

pub(crate) struct PreparedPlayer {
    instruments: InstrumentSet,
    stream: cpal::Stream,
    changes: SyncSender<EngineChange>,
    retired: Receiver<Box<LiveEngine>>,
    channels: usize,
    deadline: Arc<AtomicU64>,
    applied: Arc<AtomicU64>,
    pub(crate) sample_rate: u32,
}

impl PreparedPlayer {
    pub(crate) fn new(
        song: &Song,
        tracks: Option<&[u8]>,
        instruments: InstrumentSet,
    ) -> Result<Self, Box<dyn Error>> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("No default audio output device is available")?;
        let supported = device.default_output_config()?;
        let sample_rate = supported.sample_rate();
        let channels = usize::from(supported.channels());
        let mut engine = Self::engine(song, tracks, sample_rate, channels, instruments)?;
        let (changes, incoming) = sync_channel::<EngineChange>(1);
        let (retire, retired) = sync_channel(1);
        let mut pending = None;
        let deadline = Arc::new(AtomicU64::new(WAITING));
        let target = deadline.clone();
        let applied = Arc::new(AtomicU64::new(WAITING));
        let switched = applied.clone();
        let settings = song.settings;
        let mut playing = false;
        let mut held = false;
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
                if pending.is_none() {
                    pending = incoming.try_recv().ok();
                }
                let playback_ns = info.timestamp().playback.as_nanos();
                let switch_frame = pending
                    .as_ref()
                    .map(|change| frame_at_deadline(change.time, playback_ns, sample_rate));
                let mut first_frame = 0;
                if !playing {
                    output.fill(0.0);
                    let start = target.load(Ordering::Acquire);
                    if start == WAITING {
                        return;
                    }
                    let frames = frame_at_deadline(start, playback_ns, sample_rate);
                    if frames >= (output.len() / channels) as u128 {
                        return;
                    }
                    first_frame = frames as usize;
                    engine.handle(SynthEvent::PlayLoop(settings));
                    playing = true;
                }
                for (index, frame) in output
                    .chunks_exact_mut(channels)
                    .enumerate()
                    .skip(first_frame)
                {
                    if switch_frame == Some(index as u128)
                        && let Some(mut change) = pending.take()
                    {
                        held = change.engine.is_none();
                        if let Some(mut next) = change.engine.take() {
                            if change.keep_voices {
                                next.inherit_playing_voices(&mut engine);
                            }
                            let old = std::mem::replace(&mut engine, next);
                            let _ = retire.try_send(old);
                        }
                        switched.store(change.time, Ordering::Release);
                    }
                    if held {
                        frame.fill(0.0);
                    } else {
                        engine.next_frame(frame);
                    }
                }
            },
            move |error| {
                errors_since_report += 1;
                let now = Instant::now();
                if last_error_report.is_none_or(|last| now.duration_since(last) >= Duration::from_secs(5)) {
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
            retired,
            channels,
            deadline,
            applied,
            sample_rate,
        })
    }

    fn engine(
        song: &Song,
        tracks: Option<&[u8]>,
        sample_rate: u32,
        channels: usize,
        instruments: InstrumentSet,
    ) -> Result<Box<LiveEngine>, Box<dyn Error>> {
        let monitor = LoopMonitor::default();
        let mut engine = song.prepare_for_player(tracks, sample_rate, monitor, instruments)?;
        engine.configure_outputs(channels, MixerConfig::for_device(channels))?;

        Ok(engine)
    }

    pub(crate) fn prepare_part(
        &self,
        song: &Song,
        tracks: &[u8],
    ) -> Result<Box<LiveEngine>, Box<dyn Error>> {
        Self::engine(
            song,
            Some(tracks),
            self.sample_rate,
            self.channels,
            self.instruments,
        )
    }

    pub(crate) fn switch_at(
        &self,
        time: u64,
        next: Option<Box<LiveEngine>>,
        keep_voices: bool,
    ) -> Result<(), Box<dyn Error>> {
        while self.retired.try_recv().is_ok() {}
        self.changes
            .try_send(EngineChange {
                time,
                engine: next,
                keep_voices,
            })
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
}
