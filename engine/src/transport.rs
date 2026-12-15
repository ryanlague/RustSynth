use crate::looper::LoopSettings;

/// The single sample clock followed by every loop track and the metronome.
pub struct Transport {
    pub(crate) tempo: crate::tempo::TempoMap,
    pub time_signature: crate::tempo::TimeSignature,
    pub running: bool,
    pub settings: LoopSettings,
    pub position: usize,
    pub length: usize,
}

impl Transport {
    pub fn new(sample_rate: u32) -> Self {
        let settings = LoopSettings::default();
        Self {
            tempo: Default::default(),
            time_signature: Default::default(),
            running: false,
            settings,
            position: 0,
            length: settings.length_samples(sample_rate),
        }
    }

    pub fn play(&mut self, settings: LoopSettings, sample_rate: u32) {
        self.settings = settings;
        self.length = self.tempo.length_samples(settings, sample_rate);
        self.position = 0;
        self.running = true;
    }

    pub fn set_bpm(&mut self, bpm: f64, sample_rate: u32) {
        let old_position = self.position;
        let beat = self.tempo.beat_at(
            old_position as f64 / f64::from(sample_rate),
            self.settings.bpm,
        );
        let new_position = self.tempo.sample_at(beat, bpm, sample_rate);
        self.settings.bpm = bpm;
        self.length = self.tempo.length_samples(self.settings, sample_rate);
        self.position = new_position
            .max(usize::from(old_position > 0))
            .min(self.length - 1);
    }

    pub fn stop(&mut self) {
        self.running = false;
        self.position = 0;
    }

    pub fn advance(&mut self) -> bool {
        if !self.running {
            return false;
        }
        self.position += 1;
        if self.position == self.length {
            self.position = 0;
            return true;
        }
        false
    }
}
