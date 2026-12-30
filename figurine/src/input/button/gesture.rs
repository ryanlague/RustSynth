//! Resolve a sequence of button edges into a single band command.
use super::{Controller, Duration, Edge, ExitCallback, Instant};

const TAP_GAP: Duration = Duration::from_millis(300);
const HOLD: Duration = Duration::from_millis(800);
const POWER_OFF: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Gestures {
    down: Option<Instant>,
    released: Option<Instant>,
    taps: u8,
}

#[derive(Debug, PartialEq)]
pub(super) enum Gesture {
    Tap,
    Double,
    Triple,
    Stop,
    PowerOff,
}

impl Gesture {
    pub(super) fn send(
        &self,
        controller: &Controller,
        exit: &ExitCallback,
    ) -> controller::Result<()> {
        match self {
            Self::Tap => controller.toggle(),
            Self::Double => controller.next_song(),
            Self::Triple => controller.previous_song(),
            Self::Stop => controller.stop(),
            Self::PowerOff => {
                exit();
                Ok(())
            }
        }
    }
}

impl Gestures {
    pub(super) fn is_down(&self) -> bool {
        self.down.is_some()
    }

    // Zero means normal ring feedback. Amber begins when releasing would stop.
    pub(super) fn countdown(&self, now: Instant) -> u8 {
        let Some(elapsed) = self.down.map(|start| now.duration_since(start)) else {
            return 0;
        };
        if elapsed < HOLD {
            return 0;
        }
        let progress = (elapsed - HOLD).div_duration_f32(POWER_OFF - HOLD);
        1 + (99. * progress.min(1.)) as u8
    }

    pub(super) fn tick(&mut self, now: Instant) -> Option<Gesture> {
        let gesture = if let Some(start) = self.down {
            if now.duration_since(start) < POWER_OFF {
                return None;
            }
            Gesture::PowerOff
        } else {
            if self.taps == 0 || (self.taps < 3 && now.duration_since(self.released?) < TAP_GAP) {
                return None;
            }
            match self.taps {
                1 => Gesture::Tap,
                2 => Gesture::Double,
                _ => Gesture::Triple,
            }
        };
        *self = Self::default();
        Some(gesture)
    }

    pub(super) fn edge(&mut self, edge: Edge, now: Instant) -> Option<Gesture> {
        if edge == Edge::Cancel {
            *self = Self::default();
            return None;
        }
        let due = self.tick(now);
        if due.is_some() && edge == Edge::Up {
            return due;
        }
        match edge {
            Edge::Down => {
                self.down.get_or_insert(now);
            }
            Edge::Up => {
                let start = self.down.take()?;
                if now.duration_since(start) >= HOLD {
                    *self = Self::default();
                    return Some(Gesture::Stop);
                }
                self.released = Some(now);
                self.taps += 1;
            }
            _ => {}
        }
        due.or_else(|| self.tick(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_requires_release_and_shutdown_never_sends_stop() {
        let start = Instant::now();
        let mut g = Gestures::default();
        for length in [HOLD, POWER_OFF - Duration::from_millis(1)] {
            g.edge(Edge::Down, start);
            assert_eq!(g.tick(start + length), None);
            assert!(g.countdown(start + length) > 0);
            assert_eq!(g.edge(Edge::Up, start + length), Some(Gesture::Stop));
            assert_eq!(g.tick(start + POWER_OFF), None);
        }
        g.edge(Edge::Down, start);
        assert_eq!(g.tick(start + POWER_OFF), Some(Gesture::PowerOff));
        assert_eq!(g.tick(start + POWER_OFF * 2), None);
        assert_eq!(g.edge(Edge::Up, start + POWER_OFF * 3), None);
        g.edge(Edge::Down, start);
        assert_eq!(g.edge(Edge::Up, start + POWER_OFF), Some(Gesture::PowerOff));
        g.edge(Edge::Down, start);
        assert_eq!(g.edge(Edge::Cancel, start + HOLD), None);
        assert_eq!(g.tick(start + POWER_OFF), None);
    }

    #[test]
    fn cancels_stale_sequences_and_ignores_repeated_edges() {
        let start = Instant::now();
        let mut g = Gestures::default();
        for edge in [Edge::Down, Edge::Up, Edge::Down, Edge::Cancel] {
            assert_eq!(g.edge(edge, start), None);
        }
        assert_eq!(g.tick(start + HOLD), None);
        for edge in [Edge::Up, Edge::Down, Edge::Down, Edge::Up, Edge::Up] {
            assert_eq!(g.edge(edge, start + HOLD), None);
        }
        assert_eq!(g.tick(start + HOLD + TAP_GAP), Some(Gesture::Tap));
    }

    #[test]
    fn taps_wait_for_follow_up_but_triple_tap_is_immediate() {
        for (count, expected) in [
            (1, Gesture::Tap),
            (2, Gesture::Double),
            (3, Gesture::Triple),
        ] {
            let mut g = Gestures::default();
            let mut at = Instant::now();
            for i in 1..=count {
                assert_eq!(g.edge(Edge::Down, at), None);
                assert!(g.is_down());
                at += Duration::from_millis(50);
                assert_eq!(g.edge(Edge::Up, at), (i == 3).then_some(Gesture::Triple));
                assert!(!g.is_down());
                at += Duration::from_millis(100);
            }
            assert_eq!(g.tick(at), None);
            assert_eq!(g.tick(at + TAP_GAP), (count != 3).then_some(expected));
        }
    }
}
