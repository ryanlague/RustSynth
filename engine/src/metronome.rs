use crate::{config, transport::Transport};
pub struct Metronome {
    sample_rate: u32,
    enabled: bool,
    next_beat: u32,
    elapsed: usize,
    remaining: usize,
    frequency: f64,
    accent: bool,
}

impl Metronome {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            enabled: true,
            next_beat: 0,
            elapsed: 0,
            remaining: 0,
            frequency: 0.0,
            accent: false,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.remaining = 0;
        }
    }

    pub(crate) fn seek(&mut self, clock: &Transport) {
        let unit = clock.time_signature.unit();
        let beats = (f64::from(clock.settings.beats) / unit).ceil() as u32;
        self.next_beat = (0..beats)
            .find(|&beat| {
                clock
                    .tempo
                    .sample_at(f64::from(beat) * unit, clock.settings.bpm, self.sample_rate)
                    >= clock.position
            })
            .unwrap_or(beats);
    }

    pub fn next_sample(&mut self, clock: &Transport) -> f64 {
        let position = clock.position;
        if !clock.running {
            self.remaining = 0;
            self.next_beat = 0;
            return 0.0;
        };
        if position == 0 {
            self.next_beat = 0;
        }
        let beat = f64::from(self.next_beat) * clock.time_signature.unit();
        let beat_sample = clock
            .tempo
            .sample_at(beat, clock.settings.bpm, self.sample_rate);
        if beat < f64::from(clock.settings.beats) && position >= beat_sample {
            if self.enabled {
                self.accent = clock.time_signature.downbeat(self.next_beat);
                self.frequency = if self.accent {
                    config::CLICK_ACCENT_FREQUENCY_HZ
                } else {
                    config::CLICK_FREQUENCY_HZ
                };
                self.elapsed = 0;
                self.remaining =
                    (f64::from(self.sample_rate) * config::CLICK_DURATION_SEC).ceil() as usize;
            }
            self.next_beat += 1;
        }
        if self.remaining == 0 {
            return 0.0;
        }
        let duration = self.elapsed + self.remaining;
        let gain = self.remaining as f64 / duration as f64;
        let phase = std::f64::consts::TAU * self.frequency * self.elapsed as f64
            / f64::from(self.sample_rate);
        self.elapsed += 1;
        self.remaining -= 1;
        phase.sin()
            * gain
            * gain
            * if self.accent {
                config::CLICK_ACCENT_AMPLITUDE
            } else {
                config::CLICK_AMPLITUDE
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eighth_note_pickup_precedes_the_first_accent() {
        let mut click = Metronome::new(8000);
        let mut clock = Transport::new(8000);
        clock.time_signature = crate::tempo::TimeSignature {
            numerator: 3,
            denominator: 8,
            pickup: 1,
        };
        clock.play(
            crate::looper::LoopSettings {
                beats: 4,
                bpm: 120.,
            },
            8000,
        );
        for (index, bar, accent) in [
            (0, 0, false),
            (1, 1, true),
            (2, 1, false),
            (3, 1, false),
            (4, 2, true),
        ] {
            clock.position = index * 2000;
            click.seek(&clock);
            click.next_sample(&clock);
            assert_eq!(click.accent, accent);
            assert_eq!(clock.time_signature.bar(index as f64 * 0.5), bar);
        }
    }

    #[test]
    fn fractional_beat_positions_stay_aligned_across_loop_passes() {
        let mut click = Metronome::new(8_000);
        click.set_enabled(true);
        let mut clock = Transport::new(8000);
        clock.play(
            crate::looper::LoopSettings {
                beats: 3,
                bpm: 60.0 * 8000.0 / 3890.0,
            },
            8000,
        );
        let length = clock.length;
        for _ in 0..3 {
            for position in 0..length {
                clock.position = position;
                click.next_sample(&clock);
                if position == 0 {
                    assert_eq!(click.frequency, 1760.0);
                }
                if position == 3_890 {
                    assert_eq!(click.frequency, 1175.0);
                    assert_eq!(click.next_beat, 2);
                }
                if position == 7_780 {
                    assert_eq!(click.next_beat, 3);
                }
            }
        }
        clock.stop();
        assert_eq!(click.next_sample(&clock), 0.0);
    }
}
