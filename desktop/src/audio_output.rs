//! Device discovery and stream ownership; one engine survives output switches.
use crate::{
    audio_settings::{AudioSettings, DeviceStatus, frames_ms},
    audio_settings_ui::SettingsAction,
    config,
    live_engine::LiveEngine,
    mixer::{Mixer, MixerConfig},
    oscilloscope::Oscilloscope,
    synth_event::SynthEvent,
};
use cpal::{
    FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering},
    mpsc::Receiver,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutputChoice {
    pub id: String,
    pub name: String,
    pub channels: usize,
}
struct Device {
    id: String,
    name: String,
    channels: usize,
    device: cpal::Device,
}
struct Renderer {
    engine: LiveEngine,
    receiver: Receiver<SynthEvent>,
    scope: Oscilloscope,
}

#[derive(Clone)]
struct Lane {
    buffer: Arc<crate::output_buffer::OutputBuffer>,
    offset: usize,
    channels: usize,
}
#[derive(Clone)]
enum StreamRole {
    Master { total: usize, lanes: Vec<Lane> },
    Follower(Arc<crate::output_buffer::OutputBuffer>),
}

struct StreamMetrics {
    callback_frames: AtomicUsize,
    driver_us: AtomicU64,
    missing: AtomicU64,
    dropped: AtomicU64,
    skipped: AtomicU64,
    drift_ppm: AtomicI32,
    buffering: AtomicBool,
}
impl Default for StreamMetrics {
    fn default() -> Self {
        Self {
            callback_frames: AtomicUsize::new(0),
            driver_us: AtomicU64::new(u64::MAX),
            missing: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            drift_ppm: AtomicI32::new(0),
            buffering: AtomicBool::new(false),
        }
    }
}
struct DeviceMonitor {
    name: String,
    clock: bool,
    rate: u32,
    channels: usize,
    requested_frames: Option<u32>,
    queue: Option<Arc<crate::output_buffer::OutputBuffer>>,
    metrics: Arc<StreamMetrics>,
}
impl DeviceMonitor {
    fn snapshot(&self, engine_rate: u32) -> DeviceStatus {
        let queued = self.queue.as_ref().map_or(0, |buffer| buffer.available());
        let latency = self.metrics.driver_us.load(Ordering::Relaxed);
        DeviceStatus {
            name: self.name.clone(),
            clock: self.clock,
            rate: self.rate,
            channels: self.channels,
            requested_frames: self.requested_frames,
            callback_frames: self.metrics.callback_frames.load(Ordering::Relaxed),
            driver_latency_ms: (latency != u64::MAX).then_some(latency as f64 / 1000.0),
            queued_frames: queued,
            queue_capacity: self.queue.as_ref().map_or(0, |buffer| buffer.capacity()),
            queue_ms: frames_ms(queued, engine_rate),
            missing_frames: self.metrics.missing.load(Ordering::Relaxed),
            dropped_frames: self.metrics.dropped.load(Ordering::Relaxed),
            skipped_callbacks: self.metrics.skipped.load(Ordering::Relaxed),
            drift_ppm: self.metrics.drift_ppm.load(Ordering::Relaxed),
            buffering: self.metrics.buffering.load(Ordering::Relaxed),
        }
    }
    fn reset(&self) {
        self.metrics.missing.store(0, Ordering::Relaxed);
        self.metrics.dropped.store(0, Ordering::Relaxed);
        self.metrics.skipped.store(0, Ordering::Relaxed);
    }
}
struct StreamSetup {
    rate: u32,
    role: StreamRole,
    settings: AudioSettings,
    metrics: Arc<StreamMetrics>,
}

struct OutputPlan {
    devices: Vec<OutputChoice>,
    compiled: MixerConfig,
    channel_delays_ms: Vec<f32>,
    channels: usize,
}
fn output_plan(
    config: &MixerConfig,
    choices: &[OutputChoice],
    default: &str,
) -> Result<OutputPlan, String> {
    config.validate(config::MAX_OUTPUT_CHANNELS)?;
    let mut ids = vec![default.to_string()];
    for bus in &config.buses {
        if let Some(id) = &bus.device
            && !ids.contains(id)
        {
            ids.push(id.clone());
        }
    }
    ids[1..].sort();
    let mut devices = Vec::new();
    let mut channels = 0;
    for id in ids {
        let device = choices
            .iter()
            .find(|device| device.id == id)
            .ok_or_else(|| {
                format!(
                    "Audio output {id} is unavailable. Refresh or choose another device on its bus."
                )
            })?;
        if device.channels == 0 {
            return Err(format!(
                "{} has no supported output configuration",
                device.name
            ));
        }
        channels += device.channels;
        if channels > config::MAX_OUTPUT_CHANNELS {
            return Err(format!(
                "Output channel limit reached: {} total across active devices",
                config::MAX_OUTPUT_CHANNELS
            ));
        }
        devices.push(device.clone());
    }
    let channel_delays_ms = devices
        .iter()
        .flat_map(|device| {
            let ms = config
                .output_delays
                .iter()
                .find(|delay| delay.device == device.id)
                .map_or(0.0, |delay| delay.delay_ms);
            std::iter::repeat_n(ms, device.channels)
        })
        .collect();
    let mut compiled = config.clone();
    for bus in &mut compiled.buses {
        let target = bus.device.as_deref().unwrap_or(default);
        let mut offset = 0;
        for device in &devices {
            if device.id == target {
                for channel in bus.outputs.iter_mut().flatten() {
                    if usize::from(*channel) > device.channels {
                        return Err(format!(
                            "Bus {} uses output {}; {} has only {} channels",
                            bus.name, channel, device.name, device.channels
                        ));
                    }
                    *channel += offset as u8;
                }
                break;
            }
            offset += device.channels;
        }
        bus.device = None;
    }
    compiled.validate(channels)?;
    Ok(OutputPlan {
        devices,
        compiled,
        channel_delays_ms,
        channels,
    })
}

fn available_default<'a>(
    choices: &'a [OutputChoice],
    selected: Option<&str>,
    system: Option<&str>,
) -> Result<&'a OutputChoice, String> {
    selected
        .into_iter()
        .chain(system)
        .find_map(|id| {
            choices
                .iter()
                .find(|device| device.id == id && device.channels > 0)
        })
        .or_else(|| choices.iter().find(|device| device.channels > 0))
        .ok_or_else(|| "No usable audio output is available. Connect a device and refresh.".into())
}

fn fallback_missing_devices(
    mixer: &mut MixerConfig,
    choices: &[OutputChoice],
    default: &OutputChoice,
) -> Vec<String> {
    let mut warnings = Vec::new();
    for bus in &mut mixer.buses {
        let missing = bus
            .device
            .as_ref()
            .filter(|id| {
                !choices
                    .iter()
                    .any(|device| &device.id == *id && device.channels > 0)
            })
            .cloned();
        if let Some(id) = missing {
            warnings.push(format!(
                "{}: output {id} is unavailable; using Default ({}) instead.",
                bus.name, default.name
            ));
            bus.device = None;
        }
        if bus.device.is_none() {
            let invalid_channels = bus
                .outputs
                .iter()
                .flatten()
                .any(|channel| usize::from(*channel) > default.channels);
            if default.channels == 1 && bus.kind == crate::mixer::BusKind::Stereo {
                let connected = bus.outputs.iter().any(Option::is_some);
                bus.kind = crate::mixer::BusKind::Mono;
                bus.outputs = [connected.then_some(1), None];
                warnings.push(format!(
                    "{}: adapted to mono on {}.",
                    bus.name, default.name
                ));
            } else if invalid_channels {
                bus.outputs = [
                    Some(1),
                    (bus.kind == crate::mixer::BusKind::Stereo && default.channels > 1)
                        .then_some(2),
                ];
                warnings.push(format!(
                    "{}: reset unavailable channel assignments for {}.",
                    bus.name, default.name
                ));
            }
        }
    }
    warnings
}

pub(crate) struct AudioOutput {
    devices: Vec<Device>,
    selected: Option<String>,
    name: String,
    streams: Vec<cpal::Stream>,
    active_devices: Vec<String>,
    reconnect_pending: bool,
    buffers: Vec<(String, Arc<crate::output_buffer::OutputBuffer>)>,
    active: Arc<AtomicBool>,
    renderer: Arc<Mutex<Renderer>>,
    stream_error: Arc<Mutex<Option<String>>>,
    error: Option<String>,
    warnings: Vec<String>,
    sample_rate: u32,
    applied: Option<MixerConfig>,
    attempted: Option<MixerConfig>,
    channels: usize,
    settings: AudioSettings,
    draft: AudioSettings,
    monitors: Vec<DeviceMonitor>,
    bluetooth: crate::bluetooth_monitor::BluetoothMonitor,
}
impl AudioOutput {
    pub fn default_sample_rate() -> u32 {
        config::LIVE_SAMPLE_RATE
    }
    pub fn new(
        engine: LiveEngine,
        receiver: Receiver<SynthEvent>,
        scope: Oscilloscope,
        sample_rate: u32,
    ) -> Self {
        let default = cpal::default_host()
            .default_output_device()
            .and_then(|d| d.id().ok())
            .map(|id| id.to_string());
        let mut output = Self {
            devices: Vec::new(),
            selected: None,
            name: "No output selected".into(),
            streams: Vec::new(),
            active_devices: Vec::new(),
            reconnect_pending: false,
            buffers: Vec::new(),
            active: Arc::new(AtomicBool::new(false)),
            renderer: Arc::new(Mutex::new(Renderer {
                engine,
                receiver,
                scope,
            })),
            stream_error: Arc::new(Mutex::new(None)),
            error: None,
            warnings: Vec::new(),
            sample_rate,
            applied: None,
            attempted: None,
            channels: 2,
            settings: AudioSettings::default(),
            draft: AudioSettings::default(),
            monitors: Vec::new(),
            bluetooth: crate::bluetooth_monitor::BluetoothMonitor::default(),
        };
        output.refresh();
        let index = default
            .and_then(|id| output.devices.iter().position(|d| d.id == id))
            .or_else(|| (!output.devices.is_empty()).then_some(0));
        if let Some(index) = index
            && let Err(error) = output.select(
                index,
                MixerConfig::for_device(output.devices[index].channels),
            )
        {
            output.error = Some(error);
        }
        output
    }
    fn refresh(&mut self) {
        match cpal::default_host().output_devices() {
            Ok(devices) => {
                self.devices = devices
                    .filter_map(|device| {
                        Some(Device {
                            id: device.id().ok()?.to_string(),
                            name: device.to_string(),
                            channels: device_config(&device, self.sample_rate)
                                .map_or(0, |config| usize::from(config.channels())),
                            device,
                        })
                    })
                    .collect();
                self.error = if self.devices.is_empty() {
                    Some("No audio outputs found. Connect a device and refresh.".into())
                } else {
                    None
                };
                self.attempted = None;
            }
            Err(error) => self.error = Some(format!("Cannot list audio outputs: {error}")),
        }
    }
    pub fn refresh_routes(&mut self, mixer: &mut MixerConfig) -> Result<(), String> {
        self.refresh();
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        let system = cpal::default_host()
            .default_output_device()
            .and_then(|device| device.id().ok())
            .map(|id| id.to_string());
        let choices = self.choices();
        let default = available_default(&choices, self.selected.as_deref(), system.as_deref())?;
        let mut warnings = Vec::new();
        if self.selected.as_deref() != Some(default.id.as_str()) {
            warnings.push(format!(
                "Previous default output is unavailable; using {}.",
                default.name
            ));
            self.selected = Some(default.id.clone());
            self.name = default.name.clone();
        }
        warnings.extend(fallback_missing_devices(mixer, &choices, default));
        for warning in warnings {
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
        // Refresh also reconnects devices that returned under the same ID.
        self.applied = None;
        self.attempted = None;
        self.reconnect_pending = true;
        Ok(())
    }
    pub fn choices(&self) -> Vec<OutputChoice> {
        self.devices
            .iter()
            .map(|device| OutputChoice {
                id: device.id.clone(),
                name: device.name.clone(),
                channels: device.channels,
            })
            .collect()
    }
    pub fn default_id(&self) -> Option<&str> {
        self.selected.as_deref()
    }
    pub fn prepare(&self, config: &MixerConfig) -> Result<(Box<Mixer>, usize), String> {
        let plan = output_plan(
            config,
            &self.choices(),
            self.selected
                .as_deref()
                .ok_or("Choose an audio output first")?,
        )?;
        Ok((
            Mixer::prepare_with_output_delays(
                plan.compiled,
                plan.channels,
                self.sample_rate,
                &plan.channel_delays_ms,
            )?,
            plan.channels,
        ))
    }
    pub fn sync(&mut self, config: &MixerConfig) -> Option<usize> {
        if self.applied.as_ref() == Some(config) || self.attempted.as_ref() == Some(config) {
            return None;
        }
        self.attempted = Some(config.clone());
        let result = self
            .selected
            .clone()
            .ok_or_else(|| "Choose an audio output first".to_string())
            .and_then(|id| self.configure(config.clone(), &id, false));
        match result {
            Ok(channels) => Some(channels),
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }
    pub fn poll_health(&mut self) {
        self.bluetooth.poll();
        if let Some(error) = self.stream_error.lock().unwrap().take() {
            self.error = Some(error);
        }
        for monitor in &self.monitors {
            if let Some(buffer) = &monitor.queue {
                let (dropped, missing) = buffer.take_errors();
                monitor
                    .metrics
                    .dropped
                    .fetch_add(dropped as u64, Ordering::Relaxed);
                monitor
                    .metrics
                    .missing
                    .fetch_add(missing as u64, Ordering::Relaxed);
                if dropped > 0 || missing > 0 {
                    self.error = Some(format!(
                        "Audio buffer error on {}: {dropped} dropped frames, {missing} missing frames. See Bluetooth & audio settings.",
                        monitor.name
                    ));
                }
            }
        }
    }

    pub fn show(&mut self, ui: &mut eframe::egui::Ui, mixer: &mut MixerConfig) -> Option<usize> {
        let mut selected = None;
        ui.horizontal_wrapped(|ui| {
            ui.label("Default output");
            eframe::egui::ComboBox::from_id_salt("audio_output_device")
                .width(230.0)
                .selected_text(&self.name)
                .show_ui(ui, |ui| {
                    for (index, device) in self.devices.iter().enumerate() {
                        if ui
                            .selectable_label(
                                self.selected.as_ref() == Some(&device.id),
                                &device.name,
                            )
                            .clicked()
                        {
                            selected = Some(index);
                        }
                    }
                });
            if ui
                .button("Refresh")
                .on_hover_text("Find connected audio outputs, including Bluetooth speakers")
                .clicked()
                && let Err(error) = self.refresh_routes(mixer)
            {
                self.error = Some(error);
            }
        });
        self.show_alerts(ui);
        let delay_changed = crate::audio_settings_ui::output_delays(ui, &self.choices(), mixer);
        let diagnostics: Vec<_> = self
            .monitors
            .iter()
            .map(|monitor| monitor.snapshot(self.sample_rate))
            .collect();
        let action = crate::audio_settings_ui::show(
            ui,
            &mut self.draft,
            self.settings,
            self.sample_rate,
            &diagnostics,
            &mut self.bluetooth,
        );
        let result = if let Some(index) = selected {
            Some(self.select(index, mixer.clone()))
        } else if delay_changed {
            Some(self.configure_project(mixer))
        } else {
            match action {
                SettingsAction::Apply => Some(self.apply_settings(self.draft, mixer)),
                SettingsAction::Reconnect => Some(self.configure_project_force(mixer)),
                SettingsAction::ResetStats => {
                    for monitor in &self.monitors {
                        monitor.reset();
                    }
                    self.error = None;
                    None
                }
                SettingsAction::None => None,
            }
        };
        result.and_then(|result| match result {
            Ok(channels) => Some(channels),
            Err(error) => {
                self.error = Some(error);
                None
            }
        })
    }
    pub fn show_alerts(&mut self, ui: &mut eframe::egui::Ui) {
        if !self.warnings.is_empty() {
            let color = eframe::egui::Color32::from_rgb(235, 190, 90);
            ui.colored_label(color, "Output routing warnings");
            for warning in &self.warnings {
                ui.colored_label(color, warning);
            }
            if ui.small_button("Dismiss warnings").clicked() {
                self.warnings.clear();
            }
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
    }
    fn apply_settings(
        &mut self,
        settings: AudioSettings,
        mixer: &MixerConfig,
    ) -> Result<usize, String> {
        settings.validate()?;
        let previous = self.settings;
        self.settings = settings;
        match self.configure_project_force(mixer) {
            Ok(channels) => {
                self.draft = settings;
                Ok(channels)
            }
            Err(error) => {
                self.settings = previous;
                Err(error)
            }
        }
    }
    fn configure_project_force(&mut self, mixer: &MixerConfig) -> Result<usize, String> {
        let id = self
            .selected
            .clone()
            .ok_or("Choose an audio output first")?;
        self.configure(mixer.clone(), &id, true)
    }
    fn select(&mut self, index: usize, mixer: MixerConfig) -> Result<usize, String> {
        let device = self
            .devices
            .get(index)
            .ok_or("Output no longer available; refresh the list")?;
        let id = device.id.clone();
        let name = device.name.clone();
        let channels = self.configure(mixer, &id, true)?;
        self.selected = Some(id);
        self.name = name;
        Ok(channels)
    }
    pub fn configure_project(&mut self, mixer: &MixerConfig) -> Result<usize, String> {
        let id = self
            .selected
            .clone()
            .ok_or("Choose an audio output first")?;
        self.configure(mixer.clone(), &id, false)
    }
    fn configure(
        &mut self,
        mixer: MixerConfig,
        default: &str,
        force: bool,
    ) -> Result<usize, String> {
        self.settings.validate()?;
        let plan = output_plan(&mixer, &self.choices(), default)?;
        let prepared = Mixer::prepare_with_output_delays(
            plan.compiled,
            plan.channels,
            self.sample_rate,
            &plan.channel_delays_ms,
        )?;
        let ids: Vec<_> = plan
            .devices
            .iter()
            .map(|device| device.id.clone())
            .collect();
        if !force && !self.reconnect_pending && ids == self.active_devices {
            let mut state = self.renderer.lock().unwrap();
            let Renderer {
                engine, receiver, ..
            } = &mut *state;
            for event in receiver.try_iter() {
                engine.handle(event);
            }
            engine.update_output_mixer(plan.channels, prepared);
            engine.publish_status();
        } else {
            let gate = Arc::new(AtomicBool::new(false));
            let mut offset = plan.devices[0].channels;
            let lanes: Vec<_> = plan
                .devices
                .iter()
                .skip(1)
                .map(|device| {
                    let lane = Lane {
                        buffer: Arc::new(crate::output_buffer::OutputBuffer::new(
                            device.channels,
                            self.settings.queue_frames,
                        )),
                        offset,
                        channels: device.channels,
                    };
                    offset += device.channels;
                    lane
                })
                .collect();
            let mut streams = Vec::new();
            let mut monitors = Vec::new();
            for (index, choice) in plan.devices.iter().enumerate() {
                let device = &self
                    .devices
                    .iter()
                    .find(|device| device.id == choice.id)
                    .ok_or("Output device disappeared")?
                    .device;
                let supported = device_config(device, self.sample_rate)?;
                if usize::from(supported.channels()) != choice.channels {
                    return Err("Output configuration changed; refresh devices and retry".into());
                }
                let format = supported.sample_format();
                let rate = supported.sample_rate();
                let config = stream_config(supported, self.settings.hardware_frames);
                let requested_frames = match config.buffer_size {
                    cpal::BufferSize::Fixed(frames) => Some(frames),
                    cpal::BufferSize::Default => None,
                };
                if index > 0
                    && let Some(frames) = requested_frames
                {
                    let engine_frames = (f64::from(frames) * f64::from(self.sample_rate)
                        / f64::from(rate))
                    .ceil() as usize
                        + 2;
                    if engine_frames > self.settings.queue_frames / 2 {
                        return Err(format!(
                            "{} needs more queue capacity at {} Hz; increase the queue or reduce the device buffer",
                            choice.name, rate
                        ));
                    }
                }
                let metrics = Arc::new(StreamMetrics {
                    buffering: AtomicBool::new(index != 0),
                    ..Default::default()
                });
                monitors.push(DeviceMonitor {
                    name: choice.name.clone(),
                    clock: index == 0,
                    rate,
                    channels: choice.channels,
                    requested_frames,
                    queue: (index > 0).then(|| lanes[index - 1].buffer.clone()),
                    metrics: metrics.clone(),
                });
                let role = if index == 0 {
                    StreamRole::Master {
                        total: plan.channels,
                        lanes: lanes.clone(),
                    }
                } else {
                    StreamRole::Follower(lanes[index - 1].buffer.clone())
                };
                let setup = StreamSetup {
                    rate: self.sample_rate,
                    role,
                    settings: self.settings,
                    metrics,
                };
                macro_rules! stream {
                    ($t:ty) => {
                        build_stream::<$t>(
                            device,
                            config,
                            self.renderer.clone(),
                            gate.clone(),
                            self.stream_error.clone(),
                            setup,
                        )
                    };
                }
                let stream = match format {
                    SampleFormat::F32 => stream!(f32),
                    SampleFormat::F64 => stream!(f64),
                    SampleFormat::I8 => stream!(i8),
                    SampleFormat::I16 => stream!(i16),
                    SampleFormat::I24 => stream!(cpal::I24),
                    SampleFormat::I32 => stream!(i32),
                    SampleFormat::I64 => stream!(i64),
                    SampleFormat::U8 => stream!(u8),
                    SampleFormat::U16 => stream!(u16),
                    SampleFormat::U24 => stream!(cpal::U24),
                    SampleFormat::U32 => stream!(u32),
                    SampleFormat::U64 => stream!(u64),
                    _ => return Err(format!("Unsupported output format: {format}")),
                }
                .map_err(|error| format!("Cannot open {}: {error}", choice.name))?;
                stream
                    .play()
                    .map_err(|error| format!("Cannot start {}: {error}", choice.name))?;
                streams.push(stream);
            }
            {
                let mut state = self.renderer.lock().unwrap();
                let Renderer {
                    engine, receiver, ..
                } = &mut *state;
                for event in receiver.try_iter() {
                    engine.handle(event);
                }
                self.active.store(false, Ordering::Release);
                engine.set_output_mixer(plan.channels, prepared);
                engine.publish_status();
                gate.store(true, Ordering::Release);
            }
            self.buffers = plan
                .devices
                .iter()
                .skip(1)
                .zip(&lanes)
                .map(|(device, lane)| (device.name.clone(), lane.buffer.clone()))
                .collect();
            self.monitors = monitors;
            self.streams = streams;
            self.active = gate;
            self.active_devices = ids;
        }
        self.reconnect_pending = false;
        self.channels = plan.channels;
        self.applied = Some(mixer);
        self.attempted = None;
        self.error = None;
        *self.stream_error.lock().unwrap() = None;
        Ok(plan.channels)
    }
}

fn stream_config(supported: cpal::SupportedStreamConfig, requested: u32) -> cpal::StreamConfig {
    let size = match *supported.buffer_size() {
        cpal::SupportedBufferSize::Range { min, max } => {
            cpal::BufferSize::Fixed(requested.clamp(min, max))
        }
        cpal::SupportedBufferSize::Unknown => cpal::BufferSize::Default,
    };
    let mut config: cpal::StreamConfig = supported.into();
    config.buffer_size = size;
    config
}

fn device_config(device: &cpal::Device, rate: u32) -> Result<cpal::SupportedStreamConfig, String> {
    let ranges = device
        .supported_output_configs()
        .map_err(|e| e.to_string())?;
    choose_config(ranges, rate)
}

fn choose_config(
    ranges: impl Iterator<Item = cpal::SupportedStreamConfigRange>,
    rate: u32,
) -> Result<cpal::SupportedStreamConfig, String> {
    ranges
        .filter(|r| {
            r.channels() > 0
                && usize::from(r.channels()) <= config::MAX_OUTPUT_CHANNELS
                && !matches!(
                    r.sample_format(),
                    SampleFormat::DsdU8 | SampleFormat::DsdU16 | SampleFormat::DsdU32
                )
        })
        .map(|r| r.with_sample_rate(rate.clamp(r.min_sample_rate(), r.max_sample_rate())))
        .max_by_key(|c| {
            (
                c.sample_rate() == rate,
                c.channels(),
                c.sample_format() == SampleFormat::F32,
            )
        })
        .ok_or_else(|| {
            format!(
                "No supported PCM output configuration within {} channels",
                config::MAX_OUTPUT_CHANNELS
            )
        })
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    renderer: Arc<Mutex<Renderer>>,
    active: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    setup: StreamSetup,
) -> Result<cpal::Stream, cpal::Error> {
    let channels = usize::from(config.channels);
    let StreamSetup {
        rate,
        role,
        settings,
        metrics,
    } = setup;
    let base_ratio = f64::from(rate) / f64::from(config.sample_rate);
    let mut adapter = RateAdapter::new(rate, config.sample_rate);
    if matches!(role, StreamRole::Follower(_)) {
        adapter.passthrough = false;
    }
    let mut follower_ready = false;
    let error_active = active.clone();
    device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            data.fill(T::from_sample(0.0));
            if !active.load(Ordering::Acquire) {
                return;
            }
            metrics
                .callback_frames
                .store(data.len() / channels, Ordering::Relaxed);
            let timestamp = info.timestamp();
            let latency = timestamp
                .playback
                .checked_duration_since(timestamp.callback)
                .filter(|duration| !duration.is_zero())
                .map_or(u64::MAX, |duration| {
                    duration.as_micros().min(u128::from(u64::MAX - 1)) as u64
                });
            metrics.driver_us.store(latency, Ordering::Relaxed);
            let mut frame = [0.0; config::MAX_OUTPUT_CHANNELS];
            match &role {
                StreamRole::Master { total, lanes } => {
                    let Ok(mut state) = renderer.try_lock() else {
                        metrics.skipped.fetch_add(1, Ordering::Relaxed);
                        return;
                    };
                    if !active.load(Ordering::Acquire) {
                        return;
                    }
                    let Renderer {
                        engine,
                        receiver,
                        scope,
                    } = &mut *state;
                    for event in receiver.try_iter() {
                        engine.handle(event);
                    }
                    let mut capture = scope.try_capture();
                    for output in data.chunks_exact_mut(channels) {
                        adapter.render(&mut frame[..*total], |frame| {
                            let trigger = engine.scope_trigger();
                            let sample = engine.next_frame(frame);
                            if let Some(capture) = &mut capture {
                                capture.push(sample, trigger);
                            }
                            for lane in lanes {
                                lane.buffer
                                    .push(&frame[lane.offset..lane.offset + lane.channels]);
                            }
                        });
                        for (output, sample) in output.iter_mut().zip(&frame[..channels]) {
                            *output = T::from_sample(*sample);
                        }
                    }
                    engine.flush_scopes();
                    engine.publish_status();
                }
                StreamRole::Follower(buffer) => {
                    let needed = ((data.len() / channels) as f64 * base_ratio).ceil() as usize + 2;
                    let target = (needed + settings.reserve_frames).min(buffer.capacity() / 2);
                    if !follower_ready {
                        if buffer.available() < target {
                            return;
                        }
                        follower_ready = true;
                        metrics.buffering.store(false, Ordering::Relaxed);
                    }
                    // Independent device clocks drift; gently follow the queue's target fill.
                    let correction = if settings.drift_correction {
                        ((buffer.available() as f64 - target as f64)
                            / settings.reserve_frames as f64
                            * config::OUTPUT_DRIFT_GAIN)
                            .clamp(-config::OUTPUT_DRIFT_LIMIT, config::OUTPUT_DRIFT_LIMIT)
                    } else {
                        0.0
                    };
                    metrics
                        .drift_ppm
                        .store((correction * 1_000_000.0).round() as i32, Ordering::Relaxed);
                    adapter.ratio = base_ratio * (1.0 + correction);
                    let mut underrun = false;
                    for output in data.chunks_exact_mut(channels) {
                        adapter.render(&mut frame[..channels], |frame| {
                            underrun |= !buffer.pop(frame);
                        });
                        for (output, sample) in output.iter_mut().zip(&frame[..channels]) {
                            *output = T::from_sample(*sample);
                        }
                    }
                    if underrun {
                        follower_ready = false;
                        metrics.buffering.store(true, Ordering::Relaxed);
                        adapter.ready = false;
                        adapter.position = 0.0;
                    }
                }
            }
        },
        move |failure| {
            if error_active.load(Ordering::Acquire)
                && let Ok(mut error) = error.try_lock()
            {
                *error = Some(format!(
                    "Audio output error: {failure}. Refresh or select an output to reconnect."
                ));
            }
        },
        None,
    )
}

/// Preserve the engine clock if another device requires a different sample rate.
struct RateAdapter {
    ratio: f64,
    passthrough: bool,
    position: f64,
    ready: bool,
    previous: [f32; config::MAX_OUTPUT_CHANNELS],
    next: [f32; config::MAX_OUTPUT_CHANNELS],
}
impl RateAdapter {
    fn new(source: u32, output: u32) -> Self {
        Self {
            ratio: f64::from(source) / f64::from(output),
            passthrough: source == output,
            position: 0.0,
            ready: false,
            previous: [0.0; config::MAX_OUTPUT_CHANNELS],
            next: [0.0; config::MAX_OUTPUT_CHANNELS],
        }
    }
    fn render(&mut self, output: &mut [f32], mut source: impl FnMut(&mut [f32])) {
        if self.passthrough {
            source(output);
            return;
        }
        let channels = output.len();
        if !self.ready {
            source(&mut self.previous[..channels]);
            source(&mut self.next[..channels]);
            self.ready = true;
        }
        for (index, sample) in output.iter_mut().enumerate() {
            *sample = self.previous[index]
                + (self.next[index] - self.previous[index]) * self.position as f32;
        }
        self.position += self.ratio;
        while self.position >= 1.0 {
            self.previous = self.next;
            source(&mut self.next[..channels]);
            self.position -= 1.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stream_config(supported: cpal::SupportedStreamConfig) -> cpal::StreamConfig {
        super::stream_config(supported, config::OUTPUT_DEVICE_BUFFER_FRAMES)
    }
    #[test]
    fn output_delays_resolve_to_every_channel_of_the_target_device() {
        let choices = vec![
            OutputChoice {
                id: "laptop".into(),
                name: "Laptop".into(),
                channels: 2,
            },
            OutputChoice {
                id: "speaker".into(),
                name: "Speaker".into(),
                channels: 1,
            },
        ];
        let mut config = MixerConfig::default();
        config.buses[0].device = Some("speaker".into());
        config.buses[0].kind = crate::mixer::BusKind::Mono;
        config.buses[0].outputs = [Some(1), None];
        config.output_delays.push(crate::mixer::OutputDelay {
            device: "laptop".into(),
            delay_ms: 130.0,
        });
        config.output_delays.push(crate::mixer::OutputDelay {
            device: "speaker".into(),
            delay_ms: 10.0,
        });
        let plan = output_plan(&config, &choices, "laptop").unwrap();
        assert_eq!(plan.channel_delays_ms, vec![130.0, 130.0, 10.0]);
        assert_eq!(plan.compiled.buses[0].outputs, [Some(3), None]);
    }

    #[test]
    fn default_selection_keeps_a_usable_app_choice_before_system_fallback() {
        let choices = vec![
            OutputChoice {
                id: "app".into(),
                name: "Chosen speaker".into(),
                channels: 2,
            },
            OutputChoice {
                id: "system".into(),
                name: "System speaker".into(),
                channels: 2,
            },
            OutputChoice {
                id: "unsupported".into(),
                name: "Unavailable speaker".into(),
                channels: 0,
            },
        ];
        assert_eq!(
            available_default(&choices, Some("app"), Some("system"))
                .unwrap()
                .id,
            "app"
        );
        assert_eq!(
            available_default(&choices, Some("missing"), Some("system"))
                .unwrap()
                .id,
            "system"
        );
        assert_eq!(
            available_default(&choices, Some("unsupported"), None)
                .unwrap()
                .id,
            "app"
        );
        assert!(available_default(&choices[2..], None, None).is_err());
    }

    #[test]
    fn a_disconnected_bus_stays_disconnected_during_mono_fallback() {
        let choices = vec![OutputChoice {
            id: "mono".into(),
            name: "Mono output".into(),
            channels: 1,
        }];
        let mut mixer = MixerConfig::default();
        mixer.buses[0].device = Some("missing".into());
        mixer.buses[0].outputs = [None, None];
        fallback_missing_devices(&mut mixer, &choices, &choices[0]);
        assert_eq!(mixer.buses[0].outputs, [None, None]);
        output_plan(&mixer, &choices, "mono").unwrap();
    }

    #[test]
    fn missing_bus_devices_fall_back_without_changing_other_routes() {
        let choices = vec![
            OutputChoice {
                id: "laptop".into(),
                name: "Laptop".into(),
                channels: 2,
            },
            OutputChoice {
                id: "present".into(),
                name: "Connected speaker".into(),
                channels: 2,
            },
        ];
        let mut mixer = MixerConfig::default();
        mixer.buses[0].device = Some("missing".into());
        mixer.buses[0].gain = 0.7;
        let mut second = mixer.buses[0].clone();
        second.id = 2;
        second.device = Some("present".into());
        mixer.buses.push(second);
        mixer.add_input(crate::mixer::Source::Track(3));
        let routes = mixer.inputs.clone();
        let connected = mixer.buses[1].clone();
        let warnings = fallback_missing_devices(&mut mixer, &choices, &choices[0]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("missing") && warnings[0].contains("Laptop"));
        assert_eq!(mixer.buses[0].device, None);
        assert_eq!(mixer.buses[0].gain, 0.7);
        assert_eq!(mixer.buses[1], connected);
        assert_eq!(mixer.inputs, routes);
        output_plan(&mixer, &choices, "laptop").unwrap();
    }

    #[test]
    fn fallback_adapts_missing_stereo_devices_to_a_mono_default() {
        let choices = vec![OutputChoice {
            id: "mono".into(),
            name: "Mono speaker".into(),
            channels: 1,
        }];
        let mut mixer = MixerConfig::default();
        mixer.buses[0].device = Some("missing".into());
        let warnings = fallback_missing_devices(&mut mixer, &choices, &choices[0]);
        assert_eq!(warnings.len(), 2);
        assert_eq!(mixer.buses[0].kind, crate::mixer::BusKind::Mono);
        assert_eq!(mixer.buses[0].outputs, [Some(1), None]);
        output_plan(&mixer, &choices, "mono").unwrap();
        assert_eq!(
            available_default(&choices, Some("missing"), Some("mono"))
                .unwrap()
                .id,
            "mono"
        );
        assert!(available_default(&[], None, None).is_err());
    }

    #[test]
    fn device_health_converts_driver_time_and_queue_depth_to_milliseconds() {
        let metrics = Arc::new(StreamMetrics::default());
        metrics.driver_us.store(125_000, Ordering::Relaxed);
        metrics.callback_frames.store(1024, Ordering::Relaxed);
        metrics.missing.store(3, Ordering::Relaxed);
        let queue = Arc::new(crate::output_buffer::OutputBuffer::new(2, 8192));
        for _ in 0..480 {
            queue.push(&[0.0; 2]);
        }
        let monitor = DeviceMonitor {
            name: "Speaker".into(),
            clock: false,
            rate: 44100,
            channels: 2,
            requested_frames: Some(1024),
            queue: Some(queue),
            metrics,
        };
        let status = monitor.snapshot(48000);
        assert_eq!(status.queue_ms, 10.0);
        assert_eq!(status.driver_latency_ms, Some(125.0));
        assert_eq!(status.missing_frames, 3);
        monitor.reset();
        assert_eq!(monitor.snapshot(48000).missing_frames, 0);
    }

    #[test]
    fn hardware_buffer_request_respects_device_limits() {
        let supported =
            |buffer| cpal::SupportedStreamConfig::new(2, 48000, buffer, SampleFormat::F32);
        assert_eq!(
            stream_config(supported(cpal::SupportedBufferSize::Range {
                min: 128,
                max: 4096
            }))
            .buffer_size,
            cpal::BufferSize::Fixed(config::OUTPUT_DEVICE_BUFFER_FRAMES)
        );
        assert_eq!(
            stream_config(supported(cpal::SupportedBufferSize::Range {
                min: 128,
                max: 512
            }))
            .buffer_size,
            cpal::BufferSize::Fixed(512)
        );
        assert_eq!(
            stream_config(supported(cpal::SupportedBufferSize::Unknown)).buffer_size,
            cpal::BufferSize::Default
        );
    }

    #[test]
    fn bus_device_routes_separate_hardware_channels_and_reject_missing_devices() {
        use crate::mixer::{Bus, BusKind, Input, Send, Source};
        let choices = vec![
            OutputChoice {
                id: "laptop".into(),
                name: "Laptop".into(),
                channels: 2,
            },
            OutputChoice {
                id: "speaker".into(),
                name: "Speaker".into(),
                channels: 2,
            },
        ];
        let mut config = MixerConfig::default();
        config.buses.push(Bus {
            id: 2,
            name: "Wireless".into(),
            device: Some("speaker".into()),
            delay_ms: 0.0,
            kind: BusKind::Stereo,
            outputs: [Some(1), Some(2)],
            gain: 1.0,
            muted: false,
            solo: false,
        });
        config.inputs = vec![
            Input {
                source: Source::Synth(1),
                sends: vec![Send {
                    bus: 1,
                    gain: 1.0,
                    pan: 0.0,
                }],
            },
            Input {
                source: Source::Synth(2),
                sends: vec![Send {
                    bus: 2,
                    gain: 1.0,
                    pan: 0.0,
                }],
            },
        ];
        let plan = output_plan(&config, &choices, "laptop").unwrap();
        assert_eq!(plan.channels, 4);
        assert_eq!(plan.compiled.buses[1].outputs, [Some(3), Some(4)]);
        let mut mixer =
            Mixer::prepare_at_rate(plan.compiled, plan.channels, config::LIVE_SAMPLE_RATE).unwrap();
        mixer.begin_frame();
        mixer.add(Source::Synth(1), 0.2);
        mixer.add(Source::Synth(2), 0.7);
        let mut frame = [0.0; 4];
        mixer.finish_frame(&mut frame);
        assert_eq!(frame, [0.2, 0.2, 0.7, 0.7]);
        assert_eq!(config.buses[1].outputs, [Some(1), Some(2)]);
        assert!(output_plan(&config, &choices[..1], "laptop").is_err());
        config.buses[1].outputs[1] = Some(3);
        assert!(output_plan(&config, &choices, "laptop").is_err());
    }

    #[test]
    fn configs_prefer_engine_rate_and_support_integer_and_fallback_rates() {
        let range = |channels, min, max, format| {
            cpal::SupportedStreamConfigRange::new(
                channels,
                min,
                max,
                cpal::SupportedBufferSize::Unknown,
                format,
            )
        };
        let selected = choose_config(
            vec![
                range(6, 44100, 44100, SampleFormat::F32),
                range(2, 48000, 48000, SampleFormat::I16),
            ]
            .into_iter(),
            48000,
        )
        .unwrap();
        assert_eq!(selected.sample_rate(), 48000);
        assert_eq!(selected.channels(), 2);
        assert_eq!(selected.sample_format(), SampleFormat::I16);
        let selected = choose_config(
            vec![range(2, 44100, 44100, SampleFormat::I16)].into_iter(),
            48000,
        )
        .unwrap();
        assert_eq!(selected.sample_rate(), 44100);
        assert!(
            choose_config(
                vec![range(64, 48000, 48000, SampleFormat::F32)].into_iter(),
                48000
            )
            .is_err()
        );
        assert!(
            choose_config(
                vec![range(2, 48000, 48000, SampleFormat::DsdU8)].into_iter(),
                48000
            )
            .is_err()
        );
    }

    #[test]
    #[ignore = "requires an available audio output device"]
    fn hardware_output_switch_preserves_engine_and_rejects_invalid_routing() {
        use crate::{
            live_engine::LoopMonitor, looper::LoopSettings, synth::VoiceMode, waveform::Waveform,
        };
        let rate = AudioOutput::default_sample_rate();
        let monitor = LoopMonitor::default();
        let engine = LiveEngine::new(Waveform::Sine, VoiceMode::Polyphonic, rate, monitor.clone());
        let (_sender, receiver) = std::sync::mpsc::channel();
        let mut output = AudioOutput::new(engine, receiver, Oscilloscope::new(rate), rate);
        for device in &output.devices {
            eprintln!("Audio output: {} ({})", device.name, device.id);
        }
        assert!(output.error.is_none(), "{:?}", output.error);
        let selected = output.selected.clone().unwrap();
        let index = output
            .devices
            .iter()
            .position(|device| device.id == selected)
            .unwrap();
        output
            .renderer
            .lock()
            .unwrap()
            .engine
            .handle(SynthEvent::SetClick(false));
        output
            .renderer
            .lock()
            .unwrap()
            .engine
            .handle(SynthEvent::PlayLoop(LoopSettings {
                bpm: 120.0,
                beats: 64,
            }));
        std::thread::sleep(std::time::Duration::from_millis(50));
        let before = monitor.read();
        assert!(before.position > 0);
        let channels = output
            .select(index, MixerConfig::for_device(before.output_channels))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let after = monitor.read();
        assert!(after.position >= before.position);
        assert_eq!(after.sample_rate, before.sample_rate);
        assert_eq!(after.output_channels, channels);
        let old_settings = output.settings;
        let settings_gate = output.active.clone();
        let mut invalid_settings_config = MixerConfig::for_device(channels);
        invalid_settings_config.buses[0].outputs[0] = Some(u8::MAX);
        assert!(
            output
                .apply_settings(AudioSettings::PRESETS[3].1, &invalid_settings_config)
                .is_err()
        );
        assert_eq!(output.settings, old_settings);
        assert!(Arc::ptr_eq(&settings_gate, &output.active));
        let position = monitor.read().position;
        output
            .apply_settings(
                AudioSettings::PRESETS[3].1,
                &MixerConfig::for_device(channels),
            )
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(output.settings, AudioSettings::PRESETS[3].1);
        assert!(monitor.read().position >= position);
        assert!(
            output.monitors[0]
                .metrics
                .callback_frames
                .load(Ordering::Relaxed)
                > 0
        );
        output
            .apply_settings(old_settings, &MixerConfig::for_device(channels))
            .unwrap();
        let old_devices = output.active_devices.clone();
        let old_gate = output.active.clone();
        let mut invalid = MixerConfig::for_device(channels);
        invalid.buses[0].outputs[0] = Some(u8::MAX);
        assert!(output.select(index, invalid).is_err());
        assert!(Arc::ptr_eq(&old_gate, &output.active));
        assert_eq!(output.active_devices, old_devices);
        assert!(output.active.load(Ordering::Acquire));
        assert_eq!(output.selected.as_ref(), Some(&selected));
        let mut missing = MixerConfig::for_device(channels);
        missing.buses[0].device = Some("coreaudio:missing-test-device".into());
        output.refresh_routes(&mut missing).unwrap();
        assert_eq!(missing.buses[0].device, None);
        assert!(
            output
                .warnings
                .iter()
                .any(|warning| warning.contains("missing-test-device"))
        );
        let _ = output.prepare(&missing).unwrap();
        output.configure_project(&missing).unwrap();
        for index in 0..output.devices.len() {
            let config = device_config(&output.devices[index].device, rate).unwrap();
            let before = monitor.read().position;
            eprintln!("Testing {}: {:?}", output.devices[index].name, config);
            output
                .select(
                    index,
                    MixerConfig::for_device(usize::from(config.channels())),
                )
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1500));
            eprintln!(
                "{} advanced {} samples",
                output.devices[index].name,
                monitor.read().position - before
            );
            assert!(
                monitor.read().position > before,
                "{} never advanced its audio callback",
                output.devices[index].name
            );
            assert_eq!(monitor.read().sample_rate, rate);
            assert!(output.stream_error.lock().unwrap().is_none());
        }
        if output.devices.len() >= 2 {
            let primary = output
                .devices
                .iter()
                .position(|device| device.name.contains("MacBook Air Speakers"))
                .unwrap_or(0);
            let mut config = MixerConfig::for_device(output.devices[primary].channels);
            for (index, device) in output.devices.iter().enumerate() {
                if index == primary {
                    continue;
                }
                let mut bus = MixerConfig::for_device(device.channels).buses.remove(0);
                bus.id = config.buses.len() as u8 + 1;
                bus.name = device.name.clone();
                bus.device = Some(device.id.clone());
                config.buses.push(bus);
            }
            output
                .renderer
                .lock()
                .unwrap()
                .engine
                .handle(SynthEvent::SetClick(false));
            output.select(primary, config).unwrap();
            assert_eq!(output.streams.len(), output.devices.len());
            let before = monitor.read().position;
            let started = std::time::Instant::now();
            std::thread::sleep(std::time::Duration::from_millis(1000));
            let advanced = monitor.read().position - before;
            let expected = started.elapsed().as_secs_f64() * f64::from(rate);
            assert!((advanced as f64) > expected * 0.7);
            assert!(
                (advanced as f64) < expected * 1.3,
                "Only the master stream may advance the engine"
            );
            assert!(output.stream_error.lock().unwrap().is_none());
            for (name, buffer) in &output.buffers {
                let errors = buffer.take_errors();
                eprintln!(
                    "Follower {name}: {} queued frames, errors {errors:?}",
                    buffer.available()
                );
                assert_eq!(errors, (0, 0));
                assert!(buffer.available() < buffer.capacity());
            }
            eprintln!(
                "Simultaneous outputs advanced {} samples in {:?}",
                advanced,
                started.elapsed()
            );
        }
    }

    #[test]
    fn rate_adapter_preserves_clock_channels_and_exact_passthrough() {
        for (source_rate, output_rate) in [(48000, 48000), (48000, 44100), (44100, 48000)] {
            let mut adapter = RateAdapter::new(source_rate, output_rate);
            let mut clock = 0;
            for index in 0..output_rate {
                let mut frame = [0.0; 2];
                adapter.render(&mut frame, |frame| {
                    frame.copy_from_slice(&[clock as f32, -(clock as f32)]);
                    clock += 1;
                });
                let expected = index as f64 * f64::from(source_rate) / f64::from(output_rate);
                assert!((f64::from(frame[0]) - expected).abs() < 0.01);
                assert_eq!(frame[1], -frame[0]);
                if source_rate == output_rate {
                    assert_eq!(frame[0], index as f32);
                }
            }
            assert!((i64::from(clock) - i64::from(source_rate)).abs() <= 2);
        }
    }
}
