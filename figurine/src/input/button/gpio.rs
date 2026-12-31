//! Active-low GPIO edges with kernel contact filtering.
use super::{Button, Edge};
use crate::config::hardware::DEBOUNCE;
use gpiocdev::{
    Request,
    line::{EdgeDetection, EdgeKind, EventClock},
};
use nix::time::{ClockId, clock_gettime};
use std::{
    io,
    time::{Duration, Instant},
};

pub(crate) struct GpioButton {
    pin: Request,
    waking: bool,
}

impl GpioButton {
    pub fn open() -> io::Result<Self> {
        let wiring = crate::installation::hardware().button;
        let gpio = wiring.gpio;
        let pin = request_button(&wiring.chip, gpio)?;
        log::info!("GPIO{gpio} button ready");
        // The request is active-high and the external pull-up makes pressed low.
        let waking = pin.lone_value().map_err(io::Error::other)? == gpiocdev::line::Value::Inactive;
        Ok(Self { pin, waking })
    }
}

impl Button for GpioButton {
    fn wait(&mut self, timeout: Duration) -> io::Result<Option<(Edge, Instant)>> {
        if std::mem::take(&mut self.waking) {
            return Ok(Some((Edge::Wake, Instant::now())));
        }
        if !self
            .pin
            .wait_edge_event(timeout)
            .map_err(io::Error::other)?
        {
            return Ok(None);
        }
        let event = self.pin.read_edge_event().map_err(io::Error::other)?;
        let age = Duration::from(clock_gettime(ClockId::CLOCK_MONOTONIC)?)
            .saturating_sub(Duration::from_nanos(event.timestamp_ns));
        let edge = match event.kind {
            EdgeKind::Falling => Edge::Down,
            EdgeKind::Rising => Edge::Up,
        };
        Ok(Some((edge, Instant::now() - age)))
    }
}
fn request_button(chip: &str, gpio: u32) -> io::Result<Request> {
    // External 10 kΩ pull-up to 3.3 V. Pressing connects the pin to ground.
    Request::builder()
        .on_chip(chip)
        .with_consumer("figurine-play-pause")
        .with_line(gpio)
        .as_input()
        .with_edge_detection(EdgeDetection::BothEdges)
        .with_event_clock(EventClock::Monotonic)
        .with_debounce_period(DEBOUNCE)
        .request()
        .map_err(|error| io::Error::other(format!(
            "Cannot request GPIO{gpio} on {chip}: {error}. Check GPIO permissions, line ownership and kernel debounce support."
        )))
}
