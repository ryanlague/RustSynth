//! Check Wi-Fi off the conductor's timing thread.
use super::{config::CHECK_INTERVAL, profile::Profile};
use std::{
    io,
    sync::{Arc, mpsc},
    thread,
};

pub(super) struct Watchdog {
    stop: mpsc::Sender<()>,
    worker: thread::JoinHandle<()>,
}

impl Watchdog {
    pub(super) fn start(profile: Arc<Profile>) -> io::Result<Self> {
        let (stop, rx) = mpsc::channel();

        let worker = thread::Builder::new()
            .name("hotspot".into())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(CHECK_INTERVAL) {
                    if let Err(error) = profile.recover_hotspot() {
                        log::warn!("Cannot restore hotspot: {error}");
                    }
                }
            })?;
        Ok(Self { stop, worker })
    }

    // Wait for any in-flight recovery before removing the profile.
    pub(super) fn stop(self) {
        drop(self.stop);
        if self.worker.join().is_err() {
            log::warn!("Hotspot monitor exited unexpectedly");
        }
    }
}
