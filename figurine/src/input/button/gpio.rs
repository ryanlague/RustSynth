//! Raspberry Pi GPIO character device. The kernel queues only debounced presses.
use super::listen;
use crate::input::{ExitCallback, InputSource};
use controller::Controller;
use gpiocdev::{
    Request,
    line::{EdgeDetection, EventClock},
};
use nix::time::{ClockId, clock_gettime};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const CHIP: &str = "/dev/gpiochip0";
const GPIO: u32 = 17;
const DEBOUNCE: Duration = Duration::from_millis(25);
const STOP_CHECK: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(crate) struct ButtonInput {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl InputSource for ButtonInput {
    fn start(&mut self, controller: Controller, _exit: ExitCallback) -> io::Result<()> {
        let pin = request_button()?;
        let stop = self.stop.clone();
        let worker = thread::Builder::new()
            .name("play-button".into())
            .spawn(move || {
                if let Err(error) = listen(&stop, || wait_for_press(&pin), || controller.toggle()) {
                    log::error!(
                        "GPIO{GPIO} input stopped: {error}. Remote controls remain available."
                    );
                }
            })?;
        self.worker = Some(worker);
        log::info!("GPIO{GPIO} button ready: press to play/pause");
        Ok(())
    }
}

impl Drop for ButtonInput {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            log::error!("Button worker panicked");
        }
    }
}

fn request_button() -> io::Result<Request> {
    // External 10 kΩ pull-up to 3.3 V. Pressing connects the pin to ground.
    Request::builder()
        .on_chip(CHIP)
        .with_consumer("figurine-play-pause")
        .with_line(GPIO)
        .as_input()
        .with_edge_detection(EdgeDetection::FallingEdge)
        .with_event_clock(EventClock::Monotonic)
        .with_debounce_period(DEBOUNCE)
        .request()
        .map_err(|error| io::Error::other(format!(
            "Cannot request GPIO{GPIO} on {CHIP}: {error}. Check GPIO permissions, line ownership and kernel debounce support."
        )))
}

/// A timeout lets the worker check for shutdown without generating an event.
fn wait_for_press(pin: &Request) -> io::Result<Option<Duration>> {
    if !pin.wait_edge_event(STOP_CHECK).map_err(io::Error::other)? {
        return Ok(None);
    }
    let event = pin.read_edge_event().map_err(io::Error::other)?;
    let now = Duration::from(clock_gettime(ClockId::CLOCK_MONOTONIC)?);
    Ok(Some(
        now.saturating_sub(Duration::from_nanos(event.timestamp_ns)),
    ))
}
