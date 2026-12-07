//! Sources -> delayed mono/stereo buses -> delayed physical outputs. No bus feedback.
use crate::config;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    Track(u8),
    Synth(u8),
    Click,
}
impl Source {
    fn index(self) -> usize {
        match self {
            Self::Track(id) => usize::from(id),
            Self::Synth(id) => config::NOTE_ID_COUNT + usize::from(id),
            Self::Click => 2 * config::NOTE_ID_COUNT,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BusKind {
    Mono,
    Stereo,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bus {
    pub id: u8,
    pub name: String,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub delay_ms: f32,
    pub kind: BusKind,
    /// One-based hardware channel numbers. None disconnects that side.
    pub outputs: [Option<u8>; 2],
    pub gain: f32,
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Send {
    pub bus: u8,
    pub gain: f32,
    pub pan: f32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub source: Source,
    pub sends: Vec<Send>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputDelay {
    pub device: String,
    pub delay_ms: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MixerConfig {
    #[serde(default)]
    pub output_delays: Vec<OutputDelay>,
    pub buses: Vec<Bus>,
    pub inputs: Vec<Input>,
}
impl Default for MixerConfig {
    fn default() -> Self {
        Self {
            output_delays: Vec::new(),
            buses: vec![Bus {
                id: 1,
                name: config::MAIN_OUTPUT_DEFAULT_LABEL.into(),
                device: None,
                delay_ms: 0.0,
                kind: BusKind::Stereo,
                outputs: [Some(1), Some(2)],
                gain: 1.0,
                muted: false,
                solo: false,
            }],
            inputs: Vec::new(),
        }
    }
}
impl MixerConfig {
    pub fn save_profile(&self, path: &str) -> Result<(), String> {
        self.validate(config::MAX_OUTPUT_CHANNELS)?;
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        crate::project::write_json_file(path, &data)
    }

    pub fn load_profile(path: &str) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        if file.metadata().map_err(|e| e.to_string())?.len() > config::MAX_PROJECT_FILE_BYTES {
            return Err("Mixer profile is too large".into());
        }
        let mixer: Self = serde_json::from_reader(file).map_err(|e| e.to_string())?;
        mixer.validate(config::MAX_OUTPUT_CHANNELS)?;
        Ok(mixer)
    }

    pub fn for_device(channels: usize) -> Self {
        let mut config = Self::default();
        if channels == 1 {
            config.buses[0].kind = BusKind::Mono;
            config.buses[0].outputs[1] = None;
        }
        config
    }
    pub fn add_input(&mut self, source: Source) {
        if !self.inputs.iter().any(|input| input.source == source) {
            self.inputs.push(Input {
                source,
                sends: vec![Send {
                    bus: self.buses[0].id,
                    gain: 1.0,
                    pan: 0.0,
                }],
            });
        }
    }
    pub fn validate(&self, channels: usize) -> Result<(), String> {
        if channels == 0 || channels > config::MAX_OUTPUT_CHANNELS {
            return Err(format!(
                "Output channel count must be 1–{}",
                config::MAX_OUTPUT_CHANNELS
            ));
        }
        if self.buses.is_empty() || self.buses.len() > config::MAX_MIXER_BUSES {
            return Err(format!("Mixer needs 1–{} buses", config::MAX_MIXER_BUSES));
        }
        if self.output_delays.len() > config::MAX_OUTPUT_CHANNELS {
            return Err("Too many output delay settings".into());
        }
        for (index, delay) in self.output_delays.iter().enumerate() {
            if delay.device.is_empty()
                || delay.device.len() > config::MAX_SYNTH_NAME_BYTES
                || self.output_delays[..index]
                    .iter()
                    .any(|d| d.device == delay.device)
            {
                return Err("Output delay device IDs must be valid and unique".into());
            }
            validate_delay(delay.delay_ms)?;
        }
        let mut ids = [false; config::MAX_MIXER_BUSES + 1];
        for bus in &self.buses {
            validate_delay(bus.delay_ms)?;
            if bus.id == 0
                || usize::from(bus.id) > config::MAX_MIXER_BUSES
                || std::mem::replace(&mut ids[usize::from(bus.id)], true)
            {
                return Err("Mixer bus IDs must be unique and within the bus limit".into());
            }
            if bus
                .device
                .as_ref()
                .is_some_and(|id| id.is_empty() || id.len() > config::MAX_SYNTH_NAME_BYTES)
            {
                return Err(format!("Bus {} has an invalid output device ID", bus.id));
            }
            if bus.name.len() > config::MAX_SYNTH_NAME_BYTES {
                return Err(format!("Bus {} name is too long", bus.id));
            }
            if !bus.gain.is_finite() || !(0.0..=config::MAX_MIXER_GAIN).contains(&bus.gain) {
                return Err(format!(
                    "Bus {} gain must be 0–{}",
                    bus.id,
                    config::MAX_MIXER_GAIN
                ));
            }
            if bus.kind == BusKind::Mono && bus.outputs[1].is_some() {
                return Err(format!("Mono bus {} can have only one output", bus.id));
            }
            if bus.kind == BusKind::Stereo
                && bus.outputs[0].is_some()
                && bus.outputs[0] == bus.outputs[1]
            {
                return Err(format!(
                    "Bus {} left and right must use different outputs",
                    bus.id
                ));
            }
            let channels = if bus.device.is_some() {
                config::MAX_OUTPUT_CHANNELS
            } else {
                channels
            };
            for output in bus.outputs.iter().flatten() {
                if *output == 0 || usize::from(*output) > channels {
                    return Err(format!(
                        "Bus {} uses output {}; this device exposes outputs 1–{}",
                        bus.id, output, channels
                    ));
                }
            }
        }
        let mut sources = [false; config::MIXER_SOURCE_COUNT];
        for input in &self.inputs {
            if matches!(input.source, Source::Track(0) | Source::Synth(0))
                || std::mem::replace(&mut sources[input.source.index()], true)
            {
                return Err("Mixer inputs must have unique, nonzero source IDs".into());
            }
            let mut sends = [false; config::MAX_MIXER_BUSES + 1];
            for send in &input.sends {
                if send.bus == 0
                    || usize::from(send.bus) > config::MAX_MIXER_BUSES
                    || !ids[usize::from(send.bus)]
                    || std::mem::replace(&mut sends[usize::from(send.bus)], true)
                {
                    return Err("A send references a missing or duplicate bus".into());
                }
                if !send.gain.is_finite()
                    || !(0.0..=config::MAX_MIXER_GAIN).contains(&send.gain)
                    || !send.pan.is_finite()
                    || !(-1.0..=1.0).contains(&send.pan)
                {
                    return Err(format!(
                        "Send gain must be 0–{} and pan must be −1–1",
                        config::MAX_MIXER_GAIN
                    ));
                }
            }
        }
        Ok(())
    }
}
fn validate_delay(ms: f32) -> Result<(), String> {
    if !ms.is_finite() || !(0.0..=config::MAX_AUDIO_DELAY_MS).contains(&ms) {
        return Err(format!(
            "Audio delay must be 0–{} ms",
            config::MAX_AUDIO_DELAY_MS
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Default)]
struct Gains {
    left: f32,
    right: f32,
}

pub struct Mixer {
    pub config: MixerConfig,
    // Direct indexing: no route searching, allocation, or locking in render calls.
    sends: Box<[[Gains; config::MAX_MIXER_BUSES]]>,
    sums: [[f64; 2]; config::MAX_MIXER_BUSES],
    peaks: [f32; config::MAX_MIXER_BUSES],
    levels: [f32; config::MAX_MIXER_BUSES],
    meter_decay: f32,
    clipped: bool,
    bus_delays: Vec<crate::delay::Delay<2>>,
    output_delays: Vec<crate::delay::Delay<1>>,
}
impl Mixer {
    /// Prepare on the UI thread, then transfer ownership to audio.
    #[cfg(test)]
    pub fn prepare(config: MixerConfig, channels: usize) -> Result<Box<Self>, String> {
        Self::prepare_at_rate(config, channels, config::STATUS_FALLBACK_SAMPLE_RATE)
    }
    pub fn prepare_at_rate(
        config: MixerConfig,
        channels: usize,
        rate: u32,
    ) -> Result<Box<Self>, String> {
        Self::prepare_with_output_delays(config, channels, rate, &[])
    }
    pub fn prepare_with_output_delays(
        config: MixerConfig,
        channels: usize,
        rate: u32,
        output_ms: &[f32],
    ) -> Result<Box<Self>, String> {
        config.validate(channels)?;
        if rate == 0 || rate > config::MAX_PROJECT_SAMPLE_RATE || output_ms.len() > channels {
            return Err("Invalid delay sample rate or output channel count".into());
        }
        for ms in output_ms {
            validate_delay(*ms)?;
        }
        let bus_delays = config
            .buses
            .iter()
            .map(|bus| crate::delay::Delay::new(bus.delay_ms, rate))
            .collect();
        let output_delays = (0..channels)
            .map(|channel| {
                crate::delay::Delay::new(output_ms.get(channel).copied().unwrap_or(0.0), rate)
            })
            .collect();
        let mut sends =
            vec![[Gains::default(); config::MAX_MIXER_BUSES]; config::MIXER_SOURCE_COUNT]
                .into_boxed_slice();
        // Newly created sources automatically use the first bus, until configured.
        for row in &mut sends {
            row[0] = Gains {
                left: 1.0,
                right: 1.0,
            };
        }
        for input in &config.inputs {
            let row = &mut sends[input.source.index()];
            row.fill(Gains::default());
            for send in &input.sends {
                let index = config.buses.iter().position(|b| b.id == send.bus).unwrap();
                row[index] = if config.buses[index].kind == BusKind::Mono {
                    Gains {
                        left: send.gain,
                        right: 0.0,
                    }
                } else {
                    Gains {
                        left: send.gain * (1.0 - send.pan.max(0.0)),
                        right: send.gain * (1.0 + send.pan.min(0.0)),
                    }
                };
            }
        }
        Ok(Box::new(Self {
            config,
            sends,
            bus_delays,
            output_delays,
            sums: [[0.0; 2]; config::MAX_MIXER_BUSES],
            peaks: [0.0; config::MAX_MIXER_BUSES],
            levels: [0.0; config::MAX_MIXER_BUSES],
            meter_decay: (-1.0 / (f64::from(rate) * config::METER_RELEASE_SEC)).exp() as f32,
            clipped: false,
        }))
    }
    /// Keep existing queued samples when levels or sends change; routing/delay edits start fresh.
    pub fn inherit_delay_history(&mut self, previous: &mut Self) {
        for (index, bus) in self.config.buses.iter().enumerate() {
            if let Some(old_index) = previous.config.buses.iter().position(|old| {
                old.id == bus.id
                    && old.delay_ms == bus.delay_ms
                    && old.device == bus.device
                    && old.outputs == bus.outputs
                    && old.kind == bus.kind
            }) && self.bus_delays[index].same_length(&previous.bus_delays[old_index])
            {
                std::mem::swap(
                    &mut self.bus_delays[index],
                    &mut previous.bus_delays[old_index],
                );
            }
        }
        if self
            .config
            .buses
            .iter()
            .map(|bus| (bus.id, bus.outputs, &bus.device))
            .eq(previous
                .config
                .buses
                .iter()
                .map(|bus| (bus.id, bus.outputs, &bus.device)))
            && self.config.output_delays == previous.config.output_delays
            && self.output_delays.len() == previous.output_delays.len()
        {
            for (new, old) in self
                .output_delays
                .iter_mut()
                .zip(&mut previous.output_delays)
            {
                if new.same_length(old) {
                    std::mem::swap(new, old);
                }
            }
        }
    }
    /// Adjust meter decay only; delay buffers use the rate supplied during preparation.
    pub fn set_meter_sample_rate(&mut self, rate: u32) {
        self.meter_decay = (-1.0 / (f64::from(rate) * config::METER_RELEASE_SEC)).exp() as f32;
    }
    pub fn follow_level(&self, previous: f32, sample: f64) -> f32 {
        let level = (previous * self.meter_decay).max(sample.abs() as f32);
        if level < config::METER_SILENCE_LEVEL {
            0.0
        } else {
            level
        }
    }
    pub fn levels(&self) -> [f32; config::MAX_MIXER_BUSES] {
        self.levels
    }
    pub fn reset_source(&mut self, source: Source) {
        let row = &mut self.sends[source.index()];
        row.fill(Gains::default());
        row[0] = Gains {
            left: 1.0,
            right: 1.0,
        };
    }
    pub fn audible(&self, source: Source) -> bool {
        let has_solo = self.config.buses.iter().any(|bus| bus.solo);
        self.config
            .buses
            .iter()
            .zip(self.sends[source.index()].iter())
            .any(|(bus, send)| {
                !bus.muted
                    && (!has_solo || bus.solo)
                    && bus.gain > 0.0
                    && ((bus.outputs[0].is_some() && send.left != 0.0)
                        || (bus.kind == BusKind::Stereo
                            && bus.outputs[1].is_some()
                            && send.right != 0.0))
            })
    }
    pub fn begin_frame(&mut self) {
        self.sums.fill([0.0; 2]);
    }
    pub fn add(&mut self, source: Source, sample: f64) {
        if sample == 0.0 {
            return;
        }
        for (sum, gain) in self
            .sums
            .iter_mut()
            .zip(self.sends[source.index()].iter())
            .take(self.config.buses.len())
        {
            sum[0] += sample * f64::from(gain.left);
            sum[1] += sample * f64::from(gain.right);
        }
    }
    /// Each frame is cleared, all buses sum into hardware channels, then clip once.
    pub fn finish_frame(&mut self, frame: &mut [f32]) -> f32 {
        let mut outputs = [0.0_f64; config::MAX_OUTPUT_CHANNELS];
        let has_solo = self.config.buses.iter().any(|bus| bus.solo);
        for (index, bus) in self.config.buses.iter().enumerate() {
            self.levels[index] *= self.meter_decay;
            if self.levels[index] < config::METER_SILENCE_LEVEL {
                self.levels[index] = 0.0;
            }
            let silent = bus.muted || (has_solo && !bus.solo);
            let input = if silent {
                [0.0; 2]
            } else {
                self.sums[index].map(|sample| sample * f64::from(bus.gain))
            };
            let delayed = self.bus_delays[index].process(input);
            let count = if bus.kind == BusKind::Stereo { 2 } else { 1 };
            for side in 0..count {
                let sample = if silent { 0.0 } else { delayed[side] };
                self.peaks[index] = self.peaks[index].max(sample.abs() as f32);
                self.levels[index] = self.levels[index].max(sample.abs() as f32);
                if let Some(output) = bus.outputs[side] {
                    outputs[usize::from(output) - 1] += sample;
                }
            }
        }
        frame.fill(0.0);
        let mut monitor = 0.0;
        for ((target, sample), delay) in frame.iter_mut().zip(outputs).zip(&mut self.output_delays)
        {
            let sample = delay.process([sample])[0];
            self.clipped |= sample.abs() > 1.0;
            *target = sample.clamp(-1.0, 1.0) as f32;
            monitor += *target;
        }
        monitor / frame.len().max(1) as f32
    }
    pub fn meters(&self) -> ([f32; config::MAX_MIXER_BUSES], bool) {
        (self.peaks, self.clipped)
    }
    pub fn reset_meters(&mut self) {
        self.peaks.fill(0.0);
        self.levels.fill(0.0);
        self.clipped = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bus_solos_combine_and_mute_wins_without_changing_routes() {
        let mut config = MixerConfig::for_device(2);
        config.buses[0].kind = BusKind::Mono;
        config.buses[0].outputs = [Some(1), None];
        let mut second = config.buses[0].clone();
        second.id = 2;
        second.outputs = [Some(2), None];
        config.buses.push(second);
        config.inputs.push(Input {
            source: Source::Track(2),
            sends: vec![Send {
                bus: 2,
                gain: 1.0,
                pan: 0.0,
            }],
        });
        let mut mixer = Mixer::prepare(config, 2).unwrap();
        let inputs = [(Source::Track(1), 0.25), (Source::Track(2), 0.5)];
        assert_eq!(render(&mut mixer, &inputs, 2), vec![0.25, 0.5]);
        mixer.config.buses[0].solo = true;
        assert_eq!(render(&mut mixer, &inputs, 2), vec![0.25, 0.0]);
        assert!(mixer.audible(Source::Track(1)));
        assert!(!mixer.audible(Source::Track(2)));
        mixer.config.buses[1].solo = true;
        assert_eq!(render(&mut mixer, &inputs, 2), vec![0.25, 0.5]);
        mixer.config.buses[0].muted = true;
        assert_eq!(render(&mut mixer, &inputs, 2), vec![0.0, 0.5]);
        mixer.config.buses[0].solo = false;
        mixer.config.buses[1].solo = false;
        mixer.config.buses[0].muted = false;
        assert_eq!(render(&mut mixer, &inputs, 2), vec![0.25, 0.5]);
    }

    #[test]
    fn bus_solo_suppresses_audio_already_queued_in_another_bus() {
        let mut config = MixerConfig::for_device(1);
        config.buses[0].delay_ms = 2.0;
        let mut second = config.buses[0].clone();
        second.id = 2;
        config.buses.push(second);
        let mut mixer = Mixer::prepare_at_rate(config, 1, 1000).unwrap();
        render(&mut mixer, &[(Source::Track(1), 0.5)], 1);
        mixer.config.buses[1].solo = true;
        assert_eq!(render(&mut mixer, &[], 1), vec![0.0]);
        assert_eq!(render(&mut mixer, &[], 1), vec![0.0]);
    }

    #[test]
    fn bus_and_output_delays_add_while_live_bus_stays_immediate() {
        for (rate, output_ms) in [1000, 44100, 48000]
            .into_iter()
            .flat_map(|rate| [0.0, 20.0].map(|ms| (rate, ms)))
        {
            let mut config = MixerConfig::for_device(1);
            let mut recorded = config.buses[0].clone();
            recorded.id = 2;
            recorded.delay_ms = 10.0;
            config.buses.push(recorded);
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
                    source: Source::Track(1),
                    sends: vec![Send {
                        bus: 2,
                        gain: 1.0,
                        pan: 0.0,
                    }],
                },
            ];
            let mut mixer =
                Mixer::prepare_with_output_delays(config, 1, rate, &[output_ms]).unwrap();
            let live_frame = (f64::from(output_ms) / 1000.0 * f64::from(rate)).round() as usize;
            let recorded_frame = live_frame + (0.010 * f64::from(rate)).round() as usize;
            for index in 0..=recorded_frame + 1 {
                let inputs = if index == 0 {
                    vec![(Source::Synth(1), 0.25), (Source::Track(1), 0.5)]
                } else {
                    vec![]
                };
                let expected = if index == live_frame {
                    0.25
                } else if index == recorded_frame {
                    0.5
                } else {
                    0.0
                };
                assert_eq!(
                    render(&mut mixer, &inputs, 1),
                    vec![expected],
                    "rate {rate}, frame {index}"
                );
            }
        }
    }

    #[test]
    fn unchanged_delay_history_survives_level_edits_and_muting_is_immediate() {
        let mut config = MixerConfig::for_device(1);
        config.buses[0].delay_ms = 2.0;
        let mut old = Mixer::prepare_at_rate(config.clone(), 1, 1000).unwrap();
        assert_eq!(render(&mut old, &[(Source::Track(1), 0.5)], 1), vec![0.0]);
        config.buses[0].gain = 0.75;
        let mut new = Mixer::prepare_at_rate(config.clone(), 1, 1000).unwrap();
        new.inherit_delay_history(&mut old);
        assert_eq!(render(&mut new, &[], 1), vec![0.0]);
        assert_eq!(render(&mut new, &[], 1), vec![0.5]);
        render(&mut new, &[(Source::Track(1), 0.5)], 1);
        new.config.buses[0].muted = true;
        assert_eq!(render(&mut new, &[], 1), vec![0.0]);
        assert_eq!(render(&mut new, &[], 1), vec![0.0]);
    }

    #[test]
    fn rejects_unbounded_or_invalid_delays_before_allocation() {
        for ms in [
            -1.0,
            f32::NAN,
            f32::INFINITY,
            config::MAX_AUDIO_DELAY_MS + 1.0,
        ] {
            let mut config = MixerConfig::default();
            config.buses[0].delay_ms = ms;
            assert!(Mixer::prepare(config.clone(), 2).is_err());
            config.buses[0].delay_ms = 0.0;
            config.output_delays.push(OutputDelay {
                device: "laptop".into(),
                delay_ms: ms,
            });
            assert!(Mixer::prepare(config, 2).is_err());
        }
    }

    fn render(mixer: &mut Mixer, inputs: &[(Source, f64)], channels: usize) -> Vec<f32> {
        mixer.begin_frame();
        for (source, sample) in inputs {
            mixer.add(*source, *sample);
        }
        let mut frame = vec![99.0; channels];
        mixer.finish_frame(&mut frame);
        frame
    }
    #[test]
    fn live_meters_fall_during_silence_while_peak_readout_holds_at_all_sample_rates() {
        for rate in [8000, 48000] {
            let mut mixer = Mixer::prepare(MixerConfig::for_device(1), 1).unwrap();
            mixer.set_meter_sample_rate(rate);
            render(&mut mixer, &[(Source::Click, 0.75)], 1);
            assert_eq!(mixer.levels()[0], 0.75);
            for _ in 0..rate / 4 {
                render(&mut mixer, &[], 1);
            }
            let expected = 0.75 * (-0.25 / config::METER_RELEASE_SEC).exp() as f32;
            assert!((mixer.levels()[0] - expected).abs() < 0.002);
            assert_eq!(mixer.meters().0[0], 0.75);
            for _ in 0..rate * 2 {
                render(&mut mixer, &[], 1);
            }
            assert_eq!(mixer.levels()[0], 0.0);
            assert_eq!(mixer.meters().0[0], 0.75);
            mixer.reset_meters();
            assert_eq!(mixer.meters().0[0], 0.0);
        }
    }

    #[test]
    fn three_inputs_route_to_stereo_outputs_four_and_five_only() {
        let mut config = MixerConfig::default();
        config.buses[0].outputs = [Some(4), Some(5)];
        for id in 1..=3 {
            config.add_input(Source::Track(id));
        }
        let mut mixer = Mixer::prepare(config, 6).unwrap();
        let inputs = [
            (Source::Track(1), 0.1),
            (Source::Track(2), 0.2),
            (Source::Track(3), 0.3),
        ];
        assert_eq!(
            render(&mut mixer, &inputs, 6),
            vec![0.0, 0.0, 0.0, 0.6, 0.6, 0.0]
        );
        assert_eq!(render(&mut mixer, &[], 6), vec![0.0; 6]);
    }
    #[test]
    fn one_input_can_send_to_multiple_mono_and_stereo_buses_with_pan_and_gain() {
        let mut config = MixerConfig::default();
        config.buses.push(Bus {
            id: 2,
            name: "Aux".into(),
            device: None,
            delay_ms: 0.0,
            kind: BusKind::Mono,
            outputs: [Some(4), None],
            gain: 0.5,
            muted: false,
            solo: false,
        });
        config.inputs.push(Input {
            source: Source::Track(1),
            sends: vec![
                Send {
                    bus: 1,
                    gain: 0.5,
                    pan: 1.0,
                },
                Send {
                    bus: 2,
                    gain: 1.0,
                    pan: 0.0,
                },
            ],
        });
        config.inputs.push(Input {
            source: Source::Track(2),
            sends: vec![],
        });
        let mut mixer = Mixer::prepare(config, 4).unwrap();
        assert_eq!(
            render(
                &mut mixer,
                &[(Source::Track(1), 0.8), (Source::Track(2), 0.9)],
                4
            ),
            vec![0.0, 0.4, 0.0, 0.4]
        );
        assert!(mixer.audible(Source::Track(1)));
        assert!(!mixer.audible(Source::Track(2)));
    }
    #[test]
    fn summing_outputs_clips_only_after_all_buses_and_reports_peaks() {
        let mut config = MixerConfig::for_device(1);
        config.buses.push(Bus {
            id: 2,
            name: "Second".into(),
            device: None,
            delay_ms: 0.0,
            kind: BusKind::Mono,
            outputs: [Some(1), None],
            gain: 1.0,
            muted: false,
            solo: false,
        });
        config.inputs.push(Input {
            source: Source::Click,
            sends: vec![
                Send {
                    bus: 1,
                    gain: 1.0,
                    pan: 0.0,
                },
                Send {
                    bus: 2,
                    gain: 1.0,
                    pan: 0.0,
                },
            ],
        });
        let mut mixer = Mixer::prepare(config, 1).unwrap();
        assert_eq!(render(&mut mixer, &[(Source::Click, 0.75)], 1), vec![1.0]);
        assert!(mixer.meters().1);
        assert_eq!(mixer.meters().0[0], 0.75);
        mixer.reset_meters();
        assert!(!mixer.meters().1);
        assert_eq!(mixer.meters().0[0], 0.0);
    }
    #[test]
    fn muted_and_disconnected_buses_are_silent_and_mono_device_keeps_level() {
        let mut config = MixerConfig::for_device(1);
        config.add_input(Source::Synth(1));
        let mut mixer = Mixer::prepare(config.clone(), 1).unwrap();
        assert_eq!(
            render(&mut mixer, &[(Source::Synth(1), 0.25)], 1),
            vec![0.25]
        );
        config.buses[0].muted = true;
        let mut mixer = Mixer::prepare(config.clone(), 1).unwrap();
        assert_eq!(
            render(&mut mixer, &[(Source::Synth(1), 0.25)], 1),
            vec![0.0]
        );
        config.buses[0].muted = false;
        config.buses[0].outputs[0] = None;
        let mut mixer = Mixer::prepare(config, 1).unwrap();
        assert!(!mixer.audible(Source::Synth(1)));
        assert_eq!(
            render(&mut mixer, &[(Source::Synth(1), 0.25)], 1),
            vec![0.0]
        );
    }
    #[test]
    fn invalid_routes_channels_gains_and_bus_limits_are_rejected() {
        let mut config = MixerConfig::default();
        config.buses[0].outputs = [Some(4), Some(5)];
        assert!(
            config
                .validate(2)
                .unwrap_err()
                .contains("this device exposes")
        );
        config.buses[0].outputs = [Some(1), Some(1)];
        assert!(config.validate(2).is_err());
        config.buses[0].outputs = [Some(1), Some(2)];
        config.add_input(Source::Click);
        config.inputs[0].sends[0].gain = f32::NAN;
        assert!(config.validate(2).is_err());
        config.inputs[0].sends[0].gain = 1.0;
        config.inputs[0].sends[0].bus = 8;
        assert!(config.validate(2).is_err());
        config.inputs.clear();
        config.buses = vec![config.buses[0].clone(); config::MAX_MIXER_BUSES + 1];
        assert!(config.validate(2).is_err());
    }
}
