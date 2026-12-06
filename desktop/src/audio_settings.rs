//! Bounded, session-local audio settings, independent of musical projects.
use crate::config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AudioSettings {
    pub hardware_frames: u32,
    pub queue_frames: usize,
    pub reserve_frames: usize,
    pub drift_correction: bool,
}
impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            hardware_frames: config::OUTPUT_DEVICE_BUFFER_FRAMES,
            queue_frames: config::OUTPUT_BUFFER_FRAMES,
            reserve_frames: config::OUTPUT_BUFFER_TARGET,
            drift_correction: true,
        }
    }
}
impl AudioSettings {
    pub const PRESETS: [(&str, Self); 4] = [
        (
            "Low latency",
            Self {
                hardware_frames: 256,
                queue_frames: 2048,
                reserve_frames: 256,
                drift_correction: true,
            },
        ),
        (
            "Balanced",
            Self {
                hardware_frames: 512,
                queue_frames: 4096,
                reserve_frames: 1024,
                drift_correction: true,
            },
        ),
        (
            "Stable Bluetooth",
            Self {
                hardware_frames: 1024,
                queue_frames: 8192,
                reserve_frames: 2048,
                drift_correction: true,
            },
        ),
        (
            "Extra safe",
            Self {
                hardware_frames: 2048,
                queue_frames: 16384,
                reserve_frames: 4096,
                drift_correction: true,
            },
        ),
    ];
    pub fn validate(self) -> Result<(), String> {
        if !(config::MIN_DEVICE_BUFFER_FRAMES..=config::MAX_DEVICE_BUFFER_FRAMES)
            .contains(&self.hardware_frames)
        {
            return Err(format!(
                "Device buffer must be {}–{} frames",
                config::MIN_DEVICE_BUFFER_FRAMES,
                config::MAX_DEVICE_BUFFER_FRAMES
            ));
        }
        if !(config::MIN_OUTPUT_QUEUE_FRAMES..=config::MAX_OUTPUT_QUEUE_FRAMES)
            .contains(&self.queue_frames)
        {
            return Err(format!(
                "Output queue must be {}–{} frames",
                config::MIN_OUTPUT_QUEUE_FRAMES,
                config::MAX_OUTPUT_QUEUE_FRAMES
            ));
        }
        if self.queue_frames < (self.hardware_frames as usize + 2) * 2 {
            return Err("Queue capacity must hold at least two hardware buffers; increase the queue or reduce the device buffer".into());
        }
        if self.reserve_frames == 0 || self.reserve_frames > self.queue_frames / 2 {
            return Err(
                "Buffer reserve must be positive and at most half the queue capacity".into(),
            );
        }
        Ok(())
    }
    pub fn reserve_ms(self, rate: u32) -> f64 {
        frames_ms(self.reserve_frames, rate)
    }
}
pub(crate) fn frames_ms(frames: usize, rate: u32) -> f64 {
    frames as f64 * 1000.0 / f64::from(rate.max(1))
}

#[derive(Clone, Debug)]
pub(crate) struct DeviceStatus {
    pub name: String,
    pub clock: bool,
    pub rate: u32,
    pub channels: usize,
    pub requested_frames: Option<u32>,
    pub callback_frames: usize,
    pub driver_latency_ms: Option<f64>,
    pub queued_frames: usize,
    pub queue_capacity: usize,
    pub queue_ms: f64,
    pub missing_frames: u64,
    pub dropped_frames: u64,
    pub skipped_callbacks: u64,
    pub drift_ppm: i32,
    pub buffering: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_and_defaults_are_valid_and_latency_tracks_sample_rate() {
        AudioSettings::default().validate().unwrap();
        for (_, preset) in AudioSettings::PRESETS {
            preset.validate().unwrap();
        }
        assert_eq!(frames_ms(480, 48000), 10.0);
        assert_eq!(frames_ms(480, 24000), 20.0);
    }
    #[test]
    fn invalid_sizes_are_rejected_before_opening_devices_or_allocating_queues() {
        for settings in [
            AudioSettings {
                queue_frames: usize::MAX,
                ..Default::default()
            },
            AudioSettings {
                hardware_frames: 0,
                ..Default::default()
            },
            AudioSettings {
                reserve_frames: AudioSettings::default().queue_frames,
                ..Default::default()
            },
            AudioSettings {
                hardware_frames: 1024,
                queue_frames: 1024,
                reserve_frames: 256,
                drift_correction: true,
            },
            AudioSettings {
                reserve_frames: 0,
                ..Default::default()
            },
        ] {
            assert!(settings.validate().is_err());
        }
    }
}
