//! Coordinate graceful departure, retry wakeups and a forced socket disconnect.
use super::Result;
use crate::{input::ExitCallback, network::DisconnectCallback};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Default)]
pub(super) struct Shutdown {
    requested: AtomicBool,
    forced: AtomicBool,
    disconnect: Mutex<Option<DisconnectCallback>>,
    retry_wakeup: Condvar,
}

impl Shutdown {
    pub(super) fn set_disconnect(&self, callback: DisconnectCallback) {
        *self.disconnect.lock().unwrap() = Some(callback);
    }

    pub(super) fn exit_callback(self: &Arc<Self>) -> ExitCallback {
        let shutdown = Arc::clone(self);
        Arc::new(move || shutdown.request())
    }

    pub(super) fn requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    pub(super) fn finish_attempt(&self, result: Result<()>) -> Result<()> {
        self.disconnect.lock().unwrap().take();
        if self.forced.load(Ordering::Acquire) {
            Ok(())
        } else {
            result
        }
    }

    pub(super) fn wait_for_retry(&self, delay: Duration) {
        // A shutdown request wakes the retry loop without polling.
        let connection = self.disconnect.lock().unwrap();
        drop(
            self.retry_wakeup
                .wait_timeout_while(connection, delay, |_| !self.requested())
                .unwrap(),
        );
    }

    fn request(&self) {
        let repeated = self.requested.swap(true, Ordering::AcqRel);
        let connection = self.disconnect.lock().unwrap();
        self.retry_wakeup.notify_all();
        let Some(disconnect) = connection.as_ref() else {
            return;
        };
        if !repeated {
            log::info!("Leave requested. Press Ctrl+C again to force disconnect.");
        } else if !self.forced.swap(true, Ordering::AcqRel)
            && let Err(error) = disconnect()
        {
            self.forced.store(false, Ordering::Release);
            log::warn!("Could not disconnect the player: {error}");
        }
    }
}

#[test]
fn repeated_exit_disconnects_only_once() {
    use std::sync::atomic::AtomicUsize;
    for presses in [1, 2, 3] {
        let shutdown = Arc::new(Shutdown::default());
        let count = Arc::new(AtomicUsize::new(0));
        let calls = count.clone();
        shutdown.set_disconnect(Box::new(move || {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }));
        for _ in 0..presses {
            shutdown.request();
        }
        assert_eq!(count.load(Ordering::Relaxed), usize::from(presses > 1));
        assert_eq!(
            shutdown.finish_attempt(Err("interrupted".into())).is_err(),
            presses == 1
        );
    }
}
