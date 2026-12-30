//! The animation produces one RGB frame for either output.

#[cfg(any(target_os = "linux", test))]
mod spi;
use super::{ConnectionState, FigurineStatus, PlaybackState, StatusReporter};
use std::{
    io, thread,
    time::{Duration, Instant},
};

pub const COUNT: usize = 24;
type Color = [u8; 3];
const AMBER: Color = [255, 96, 0];
pub const CONDUCTOR_COLOR: Color = [255, 54, 2];
const BANDMATE_COLOR: Color = [8, 78, 255];
const WHITE: Color = [255; 3];
const SWEEP_SEC: f32 = crate::config::SKIP_SWEEP.as_secs_f32();
const HOLD_PULSE_DELAY: f32 = 0.25;
const HOLD_PULSE_PERIOD: f32 = 0.20;
pub type Frame = [Color; COUNT];
#[cfg(target_os = "linux")]
const DARK: Frame = [[0; 3]; COUNT];

#[derive(Clone, Copy, Default)]
pub enum BatteryStatus {
    #[default]
    Normal,
    Low,
    Charging {
        percent: u8,
    },
}

impl BatteryStatus {
    pub fn indicate(self, frame: &mut Frame, seconds: f32) {
        const GREEN: Color = [6, 255, 48];
        match self {
            Self::Normal => {}
            Self::Low => frame[11..14].fill(AMBER),
            Self::Charging { percent: 100.. } => frame.fill(GREEN),
            Self::Charging { percent } => {
                // Show a heartbeat even at zero. Reserve the last LED for a full charge.
                let lit = (COUNT * usize::from(percent) / 100).max(1);
                let pulse = 0.58 - 0.42 * (seconds * std::f32::consts::PI).cos();
                frame[..lit].fill(shade(GREEN, pulse));
            }
        }
    }
}

pub trait LightRing: Send {
    fn conductor_color(&self) -> Color {
        CONDUCTOR_COLOR
    }
    fn battery_status(&self) -> BatteryStatus {
        BatteryStatus::Normal
    }
    fn display(&mut self, frame: &Frame, status: &FigurineStatus) -> io::Result<()>;
}

#[cfg(target_os = "linux")]
pub fn neopixel() -> io::Result<Box<dyn StatusReporter>> {
    Ok(LightRingReporter::new(spi::NeoPixelRing::open()?))
}

pub struct LightRingReporter<R> {
    ring: R,
    start: Instant,
    animator: LightAnimator,
}

impl<R: LightRing + 'static> LightRingReporter<R> {
    pub fn new(ring: R) -> Box<Self> {
        Box::new(Self {
            ring,
            start: Instant::now(),
            animator: LightAnimator::default(),
        })
    }
}

impl<R: LightRing> StatusReporter for LightRingReporter<R> {
    fn power_off(&mut self, status: &FigurineStatus) -> io::Result<()> {
        // Only this device's output worker waits for the fade.
        for step in (0..6).rev() {
            self.ring
                .display(&[shade(AMBER, step as f32 / 6.); COUNT], status)?;
            if step > 0 {
                thread::sleep(Duration::from_millis(33));
            }
        }
        Ok(())
    }

    fn update(&mut self, status: &FigurineStatus) -> io::Result<()> {
        self.animator.conductor_color = self.ring.conductor_color();
        self.animator.battery = self.ring.battery_status();
        let frame = self
            .animator
            .frame(status, self.start.elapsed().as_secs_f32());
        self.ring.display(&frame, status)
    }
}

struct LightAnimator {
    conductor_color: Color,
    level: f32,
    battery: BatteryStatus,
    was_leader: bool,
    transfer_start: Option<f32>,
    error_until: f32,
    confirmation: Option<Confirmation>,
    pressed_at: Option<f32>,
    flashes: TapFlashes,
}

impl Default for LightAnimator {
    fn default() -> Self {
        Self {
            conductor_color: CONDUCTOR_COLOR,
            level: 0.,
            battery: BatteryStatus::Normal,
            was_leader: false,
            transfer_start: None,
            error_until: 0.,
            confirmation: None,
            pressed_at: None,
            flashes: TapFlashes::default(),
        }
    }
}

/// Keep fast taps distinct without adding a separate confirmation pulse.
#[derive(Default)]
struct TapFlashes {
    pending: u8,
    started: Option<f32>,
    next_allowed: f32,
}

impl TapFlashes {
    fn white(&mut self, presses: u8, seconds: f32) -> bool {
        self.pending = self.pending.saturating_add(presses).min(3);
        if let Some(start) = self.started {
            let duration = if self.pending > 0 { 0.065 } else { 0.165 };
            if seconds - start < duration {
                return true;
            }
            self.started = None;
            self.next_allowed = seconds + 0.06;
        }
        if self.pending == 0 || seconds < self.next_allowed {
            return false;
        }
        self.pending -= 1;
        self.started = Some(seconds);
        true
    }
}

fn shade(rgb: Color, level: f32) -> Color {
    rgb.map(|v| (f32::from(v) * level).round() as u8)
}

struct Confirmation {
    start: f32,
    taps: u8,
    deadline: Option<f32>,
}

impl Confirmation {
    fn frame(&self, seconds: f32, base: Frame) -> Option<Frame> {
        let elapsed = seconds - self.start;
        // During playback the sweep starts when the player receives its audio deadline.
        let Some(end) = self.deadline else {
            return Some(base);
        };
        if seconds >= end {
            return None;
        }
        let position = elapsed / (end - self.start);
        // Pixel zero is twelve o'clock. Mirror the whole trail for previous.
        let head = (position * COUNT as f32).round();
        Some(std::array::from_fn(|i| {
            let pixel = if self.taps == 2 {
                i
            } else {
                (COUNT - i) % COUNT
            };
            let behind = (head - pixel as f32).rem_euclid(COUNT as f32);
            shade(WHITE, (1. - behind / 8.).max(0.).powi(2))
        }))
    }
}

impl LightAnimator {
    fn frame(&mut self, status: &FigurineStatus, seconds: f32) -> Frame {
        let base = self.indicators(status, seconds);

        if status.hold_percent > 0 {
            self.pressed_at = None;
            self.flashes = TapFlashes::default();
            self.confirmation = None;
            let lit = (COUNT * usize::from(status.hold_percent)).div_ceil(100);
            let color = if status.claiming {
                self.conductor_color
            } else {
                AMBER
            };
            return std::array::from_fn(|i| if i < lit { color } else { shade(color, 0.06) });
        }
        if status.presses > 0 {
            self.confirmation = None;
        }
        if matches!(status.accepted_taps, 2 | 3) {
            self.confirmation = Some(Confirmation {
                start: seconds,
                taps: status.accepted_taps,
                deadline: None,
            });
        }
        if status.button_down {
            self.pressed_at.get_or_insert(seconds);
        } else {
            self.pressed_at = None;
        }
        if self.flashes.white(status.presses, seconds) {
            return [WHITE; COUNT];
        }
        if let Some(start) = self.pressed_at {
            self.confirmation = None;
            let elapsed = seconds - start;
            if elapsed < HOLD_PULSE_DELAY {
                return base;
            }
            if (elapsed - HOLD_PULSE_DELAY) % HOLD_PULSE_PERIOD < HOLD_PULSE_PERIOD / 2. {
                return [WHITE; COUNT];
            }
            return base;
        }
        if self.flashes.pending > 0 {
            return base;
        }
        if seconds < self.error_until || status.connection != ConnectionState::Connected {
            self.confirmation = None;
            return base;
        }
        if let Some(confirmation) = &mut self.confirmation {
            // Follow the actual device deadline even if clock sync or preparation took longer.
            if confirmation.deadline.is_none() {
                if status.playback == PlaybackState::Playing {
                    confirmation.start = seconds;
                    confirmation.deadline = status
                        .song_at
                        .and_then(|at| at.checked_duration_since(Instant::now()))
                        .map(|remaining| seconds + remaining.as_secs_f32());
                } else {
                    // A selection while stopped has no audio handoff to wait for.
                    confirmation.start = seconds;
                    confirmation.deadline = Some(seconds + SWEEP_SEC);
                }
            }
            if let Some(frame) = confirmation.frame(seconds, base) {
                return frame;
            }
            self.confirmation = None;
        }
        base
    }

    fn indicators(&mut self, status: &FigurineStatus, seconds: f32) -> Frame {
        let mut base = self.playback_frame(status, seconds);
        if self.was_leader != status.leader {
            self.was_leader = status.leader;
            self.transfer_start = status.leader.then_some(seconds);
        }
        if status.connection != ConnectionState::Connected || seconds < self.error_until {
            return base;
        }
        if let Some(start) = self.transfer_start {
            let progress = (seconds - start) / SWEEP_SEC;
            if progress < 1. {
                let head = (progress * COUNT as f32) as usize;
                return std::array::from_fn(|i| {
                    let behind = (head + COUNT - i) % COUNT;
                    shade(self.conductor_color, (1. - behind as f32 / 7.).max(0.))
                });
            }
            self.transfer_start = None;
        }
        self.battery.indicate(&mut base, seconds);
        base
    }

    fn playback_frame(&mut self, status: &FigurineStatus, seconds: f32) -> Frame {
        if status.connection == ConnectionState::Error {
            self.error_until = seconds + 1.;
        }
        if seconds < self.error_until {
            return [shade([255, 16, 8], 0.6 + 0.4 * (seconds * 10.).cos()); COUNT];
        }
        if status.connection == ConnectionState::Connecting {
            self.level = 0.;
            let head = (seconds * 16.) as usize % COUNT;
            return std::array::from_fn(|i| {
                let distance = (head + COUNT - i) % COUNT;
                shade([32, 140, 255], (1. - distance as f32 / 8.).max(0.))
            });
        }
        let color = if status.leader {
            self.conductor_color
        } else {
            BANDMATE_COLOR
        };
        let level = if status.playback == PlaybackState::Playing {
            // Keep a faint beat visible through rests. Local audio drives the brighter pulses.
            let pulse = (1. - status.beat_position.fract() as f32).powi(4);
            self.level = (self.level * 0.78).max(status.amplitude.sqrt());
            (0.09 + 0.19 * pulse + self.level).min(1.)
        } else {
            self.level = 0.;
            match status.playback {
                PlaybackState::Held => 0.09,
                _ if status.leader => 0.38,
                _ => 0.18,
            }
        };
        [shade(color, level); COUNT]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn charging_arc_tracks_charge_and_preserves_the_remaining_pixels() {
        for (percent, lit) in [(0, 1), (25, 6), (50, 12), (75, 18), (99, 23), (100, 24)] {
            let meter = BatteryStatus::Charging { percent };
            let mut frame = [BANDMATE_COLOR; COUNT];
            meter.indicate(&mut frame, 0.);
            let dim = frame[0];
            assert!(dim[1] > dim[2]);
            assert!(frame[..lit].iter().all(|&p| p == dim));
            assert!(frame[lit..].iter().all(|&p| p == BANDMATE_COLOR));
            meter.indicate(&mut frame, 1.);
            assert_eq!(frame[0] == dim, percent == 100);
        }
    }

    #[test]
    fn shutdown_fades_amber_to_black_before_releasing_the_ring() {
        struct Capture(std::sync::mpsc::Sender<Color>);
        impl LightRing for Capture {
            fn display(&mut self, frame: &Frame, _: &FigurineStatus) -> io::Result<()> {
                self.0.send(frame[0]).unwrap();
                Ok(())
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = crate::status::Reporting::start(LightRingReporter::new(Capture(tx))).unwrap();
        worker.feed.button_feedback()(crate::input::ButtonEvent::PowerOff);
        drop(worker);
        let frames: Vec<_> = rx.into_iter().collect();
        let fade = &frames[frames.len() - 6..];
        assert!(
            fade.windows(2)
                .all(|pair| pair[0][0] > pair[1][0] && pair[0][1] > pair[1][1])
        );
        assert_eq!(fade.last(), Some(&[0, 0, 0]));
    }

    #[test]
    fn skips_start_with_opposite_sweeps_without_flashing() {
        for taps in [2, 3] {
            let (feed, sample) = crate::status::StatusFeed::monitor();
            feed.connected();
            let mut animator = LightAnimator::default();
            feed.button_feedback()(crate::input::ButtonEvent::AcceptedTaps(taps));
            let start = 0.;
            for quarter in 0..4 {
                let frame = animator.frame(&sample(), start + quarter as f32 * SWEEP_SEC / 4.);
                assert_ne!(frame, [WHITE; COUNT]);
                let brightest = (0..COUNT).max_by_key(|&i| frame[i][0]).unwrap();
                let clockwise = quarter * COUNT / 4;
                assert_eq!(
                    brightest,
                    if taps == 2 {
                        clockwise
                    } else {
                        (COUNT - clockwise) % COUNT
                    }
                );
            }
            feed.hold();
            let held = sample();
            let steady = LightAnimator::default().frame(&held, start + SWEEP_SEC);
            assert_eq!(animator.frame(&held, start + SWEEP_SEC), steady);
        }
    }

    #[test]
    fn delayed_handoff_finishes_the_sweep_at_the_audio_deadline() {
        let base = [shade(BANDMATE_COLOR, 0.18); COUNT];
        let mut confirmation = Confirmation {
            start: 0.,
            taps: 2,
            deadline: None,
        };
        assert_eq!(confirmation.frame(1.2, base), Some(base));
        confirmation.deadline = Some(2.);
        assert_ne!(confirmation.frame(1.99, base), Some(base));
        assert_eq!(confirmation.frame(2., base), None);
    }

    #[test]
    fn each_press_flashes_once_even_when_taps_arrive_between_frames() {
        use crate::input::ButtonEvent;
        for taps in 1..=3 {
            let (feed, sample) = crate::status::StatusFeed::monitor();
            let report = feed.button_feedback();
            feed.connected();
            let mut animator = LightAnimator::default();
            for _ in 0..taps {
                report(ButtonEvent::Pressed);
                report(ButtonEvent::Released);
            }
            if taps > 1 {
                report(ButtonEvent::AcceptedTaps(taps));
            }
            let mut flashes = 0;
            let mut was_white = false;
            let mut swept = false;
            for frame in 0..40 {
                let pixels = animator.frame(&sample(), frame as f32 / 30.);
                swept |= pixels[0] != pixels[COUNT / 2];
                let white = pixels == [WHITE; COUNT];
                if white && !was_white {
                    flashes += 1;
                }
                was_white = white;
            }
            assert_eq!(flashes, taps);
            assert_eq!(swept, taps > 1);
        }
    }

    #[test]
    fn sustained_press_pulses_until_release_or_amber_countdown() {
        use crate::input::ButtonEvent;
        let (feed, sample) = crate::status::StatusFeed::monitor();
        let report = feed.button_feedback();
        feed.connected();
        let mut animator = LightAnimator::default();
        report(ButtonEvent::Pressed);
        assert_eq!(animator.frame(&sample(), 0.), [WHITE; COUNT]);
        for (time, gap) in [(0.29, 0.39), (0.49, 0.59), (0.69, 0.79)] {
            assert_eq!(animator.frame(&sample(), time), [WHITE; COUNT]);
            assert_ne!(animator.frame(&sample(), gap), [WHITE; COUNT]);
        }
        report(ButtonEvent::Hold(1));
        assert_eq!(animator.frame(&sample(), 0.89)[0], AMBER);
        report(ButtonEvent::Released);
        report(ButtonEvent::Hold(0));
        assert_eq!(
            animator.frame(&sample(), 1.09),
            [shade(BANDMATE_COLOR, 0.18); COUNT]
        );
    }

    #[test]
    fn leader_color_and_battery_coexist_but_errors_and_holds_take_priority() {
        let (feed, sample) = crate::status::StatusFeed::monitor();
        let mut animator = LightAnimator {
            battery: BatteryStatus::Low,
            ..Default::default()
        };
        feed.connected();
        feed.leadership(true);
        animator.frame(&sample(), 0.);
        assert_eq!(
            animator.frame(&sample(), SWEEP_SEC / 4.)[6],
            CONDUCTOR_COLOR
        );
        for i in 1..=3 {
            if i == 2 {
                feed.rendered(&[0.5], || 0.25);
            }
            if i == 3 {
                feed.hold();
            }
            let frame = animator.frame(&sample(), i as f32);
            assert!(frame[0][0] > frame[0][1] && frame[0][1] > frame[0][2]);
            assert!(
                frame[..11]
                    .iter()
                    .chain(&frame[14..])
                    .all(|p| p == &frame[0])
            );
            assert_eq!(frame[11..14], [AMBER; 3]);
        }
        feed.audio_error();
        let error = animator.frame(&sample(), 4.);
        assert!(error.iter().all(|p| p == &error[0]));
        feed.button_feedback()(crate::input::ButtonEvent::Claim(50));
        assert_eq!(animator.frame(&sample(), 4.1)[..12], [CONDUCTOR_COLOR; 12]);
    }
    #[test]
    fn sweep_ready_rest_sound_hold_and_error_are_distinct() {
        let (feed, sample) = crate::status::StatusFeed::monitor();
        let mut animator = LightAnimator::default();
        let sweep = animator.frame(&sample(), 0.);
        assert_ne!(sweep, animator.frame(&sample(), 0.25));
        feed.connected();
        let ready = animator.frame(&sample(), 1.);
        assert_eq!(ready, [shade(BANDMATE_COLOR, 0.18); COUNT]);
        assert_eq!(ready, animator.frame(&sample(), 1.5));
        feed.rendered(&[0.], || 0.);
        let beat = animator.frame(&sample(), 2.);
        feed.rendered(&[0.], || 0.75);
        let rest = animator.frame(&sample(), 2.25);
        assert!(beat[0][1] > rest[0][1] && rest[0][1] > 0);
        feed.rendered(&[-0.8], || 0.75);
        let sound = animator.frame(&sample(), 2.3);
        for [r, g, b] in [ready[0], beat[0], rest[0], sound[0]] {
            assert!(b > g && g > r);
        }
        assert!(sound[0][2] > beat[0][2]);
        feed.rendered(&[0.], || 0.75);
        assert!(animator.frame(&sample(), 2.4)[0][2] < sound[0][2]);
        feed.hold();
        let held = animator.frame(&sample(), 3.);
        assert_ne!(ready, held);
        feed.audio_error();
        assert!(animator.frame(&sample(), 4.)[0][0] > held[0][0]);
        assert_eq!(animator.frame(&sample(), 5.1), held);
    }
}
