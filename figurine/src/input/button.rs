//! All buttons report edges. Gesture timing and commands live here.
use super::{ButtonEvent, ButtonFeedback, ExitCallback, InputSource};
use crate::config::button::{EDGE_CAPACITY, POLL, STALE};
use controller::Controller;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
mod gpio;

mod gesture;

use gesture::{Gesture, Gestures};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The switch was already down when the device woke up.
    Wake,
    Down,
    Up,
    Cancel,
}

pub trait Button: Send {
    fn wait(&mut self, timeout: Duration) -> io::Result<Option<(Edge, Instant)>>;
}

impl Gestures {
    fn process(&mut self, event: Option<(Edge, Instant)>) -> Option<Gesture> {
        match event {
            Some((_, time)) if time.elapsed() > STALE => {
                *self = Self::default();
                None
            }
            Some((edge, time)) => self.edge(edge, time),
            None => self.tick(Instant::now()),
        }
    }
}

/// Exercise the real switch and recognizer without dispatching band commands.
#[cfg(target_os = "linux")]
pub fn check_button(stop: &AtomicBool) -> io::Result<()> {
    let mut button = gpio::GpioButton::open()?;
    let mut gestures = Gestures::default();
    let mut presses = 0;
    println!("Press the button. Ctrl-C ends the check.");
    while !stop.load(Ordering::Relaxed) {
        let event = button.wait(POLL)?;
        if let Some((edge, _)) = event {
            if edge == Edge::Down {
                presses += 1;
            }
            println!("{edge:?} · {presses} presses");
        }
        if let Some(gesture) = gestures.process(event) {
            println!("Recognized {gesture:?}");
        }
    }
    if presses == 0 {
        return Err(io::Error::other("No presses detected"));
    }
    Ok(())
}

type Events = mpsc::Receiver<(Edge, Instant)>;

impl Button for Events {
    fn wait(&mut self, timeout: Duration) -> io::Result<Option<(Edge, Instant)>> {
        match self.recv_timeout(timeout) {
            Ok(event) => Ok(Some(event)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(_) => Err(io::Error::other("Button disconnected")),
        }
    }
}

#[derive(Clone)]
pub struct ButtonSender(mpsc::SyncSender<(Edge, Instant)>);

impl ButtonSender {
    pub fn send(&self, edge: Edge) -> io::Result<()> {
        self.0
            .try_send((edge, Instant::now()))
            .map_err(io::Error::other)
    }
}

type ButtonFactory = Box<dyn FnOnce() -> io::Result<Box<dyn Button>> + Send>;

pub struct ButtonInput {
    open: Option<ButtonFactory>,
    feedback: Option<ButtonFeedback>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl ButtonInput {
    pub fn new(button: impl Button + 'static) -> Self {
        Self::open(move || Ok(button))
    }
    #[cfg(target_os = "linux")]
    pub fn gpio() -> Self {
        Self::open(gpio::GpioButton::open)
    }
    fn open<B: Button + 'static>(open: impl FnOnce() -> io::Result<B> + Send + 'static) -> Self {
        Self {
            open: Some(Box::new(move || Ok(Box::new(open()?)))),
            stop: Arc::default(),
            feedback: None,
            worker: None,
        }
    }

    pub fn channel() -> (ButtonSender, Self) {
        let (tx, rx) = mpsc::sync_channel(EDGE_CAPACITY);
        (ButtonSender(tx), Self::new(rx))
    }
}

impl InputSource for ButtonInput {
    fn set_button_feedback(&mut self, feedback: ButtonFeedback) {
        self.feedback = Some(feedback);
    }
    fn start(&mut self, controller: Controller, exit: ExitCallback) -> io::Result<()> {
        let open = self
            .open
            .take()
            .ok_or_else(|| io::Error::other("Button already started"))?;
        let button = open()?;
        let stop = self.stop.clone();
        let feedback = self.feedback.take();
        self.worker = Some(
            thread::Builder::new()
                .name("figurine-button".into())
                .spawn(move || listen(button, controller, stop, exit, feedback))?,
        );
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

fn listen(
    mut button: Box<dyn Button>,
    controller: Controller,
    stop: Arc<AtomicBool>,
    exit: ExitCallback,
    feedback: Option<ButtonFeedback>,
) {
    let mut gestures = Gestures::default();
    let mut progress = 0;
    while !stop.load(Ordering::Relaxed) {
        let previous = gestures.is_down();
        let gesture = match button.wait(POLL) {
            Ok(event) => gestures.process(event),
            Err(error) => {
                if !stop.load(Ordering::Relaxed) {
                    log::warn!("Button input stopped: {error}");
                }
                break;
            }
        };
        if let Some(report) = &feedback {
            let current = gestures.is_down();
            if previous != current {
                report(if current {
                    ButtonEvent::Pressed
                } else {
                    ButtonEvent::Released
                });
            }
            if gesture == Some(Gesture::PowerOff) {
                report(ButtonEvent::PowerOff);
                progress = 0;
            }
            let next = gestures.countdown(Instant::now());
            if next != progress {
                report(if next > 0 && gestures.claiming() {
                    ButtonEvent::Claim(next)
                } else {
                    ButtonEvent::Hold(next)
                });
                progress = next;
            }
        }
        if let Some(gesture) = gesture
            && !stop.load(Ordering::Relaxed)
        {
            if let Err(error) = gesture.send(&controller, &exit) {
                if gesture == Gesture::Tap
                    && error
                        .downcast_ref::<io::Error>()
                        .is_some_and(|e| e.kind() == io::ErrorKind::NotConnected)
                    && let Some(report) = &feedback
                {
                    report(ButtonEvent::DisconnectedTap);
                } else {
                    log::warn!("Button {gesture:?} failed: {error}");
                }
            } else {
                log::info!("Button: {gesture:?}");
                let taps = match gesture {
                    Gesture::Tap | Gesture::Claim => continue,
                    Gesture::Double => 2,
                    Gesture::Triple => 3,
                    Gesture::PowerOff => break,
                };
                if let Some(report) = &feedback {
                    report(ButtonEvent::AcceptedTaps(taps));
                }
            }
        }
    }
    if let Some(report) = feedback {
        if gestures.is_down() {
            report(ButtonEvent::Released);
        }
        if progress != 0 {
            report(ButtonEvent::Hold(0));
        }
    }
}
