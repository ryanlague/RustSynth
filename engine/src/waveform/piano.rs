//! A struck string, its slightly detuned neighbor and a short hammer transient.
use std::f64::consts::TAU;

// Harmonic number, stretch in Hz, initial strength and damping per second.
// Stiff strings ring slightly sharp in their upper partials.
const PARTIALS: [(f64, f64, f64, f64); 9] = [
    (2.0, 0.12, 0.43, 0.65),
    (3.0, 0.48, 0.27, 1.3),
    (4.0, 1.20, 0.15, 2.2),
    (5.0, 2.40, 0.09, 4.0),
    (6.0, 4.20, 0.05, 5.5),
    (7.0, 6.72, 0.025, 7.0),
    (9.0, 14.4, 0.038, 12.0),
    (10.0, 19.8, 0.03, 15.0),
    (12.0, 34.32, 0.018, 20.0),
];

pub(super) fn sample(phase: f64, frequency: f64, time: f64, sample_rate: u32) -> f64 {
    let nyquist = f64::from(sample_rate) * 0.5;
    if frequency >= nyquist {
        return 0.0;
    }

    let mut tone = 0.76 * phase.sin();
    if frequency + 0.72 < nyquist {
        tone += 0.24 * (phase + TAU * 0.72 * time).sin();
    }
    for (harmonic, stretch, strength, damping) in PARTIALS {
        if harmonic * frequency + stretch >= nyquist {
            break;
        }
        let angle = harmonic * phase + TAU * stretch * time;
        tone += strength * angle.sin() / (1.0 + damping * time).powi(2);
    }

    // Treble strings lose energy faster. The ADSR damps the sound on key release.
    let decay = (-time * (0.52 + frequency * 0.0016)).exp();
    0.58 * tone * decay
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_notes_drop_partials_above_nyquist() {
        let phase = 0.8_f64;
        assert_eq!(sample(phase, 4000.0, 0.0, 8000), 0.0);
        let fundamental = 0.58 * phase.sin();
        assert!((sample(phase, 3000.0, 0.0, 8000) - fundamental).abs() < 1e-12);
    }

    #[test]
    fn higher_partials_fade_faster_than_the_fundamental() {
        let energy = |start: usize, harmonic: f64| {
            let mut x = 0.0;
            let mut y = 0.0;
            for i in start..start + 4410 {
                let time = i as f64 / 44100.0;
                let phase = TAU * 440.0 * time;
                let value = sample(phase % TAU, 440.0, time, 44100);
                x += value * (harmonic * phase).cos();
                y += value * (harmonic * phase).sin();
            }
            x.hypot(y)
        };
        let early = energy(0, 1.0);
        let late = energy(44100, 1.0);
        assert!(late > 0.0 && late < early * 0.5);
        assert!(energy(0, 3.0) / early > 0.1);
        assert!(energy(44100, 3.0) / late < 0.07);
    }
}
