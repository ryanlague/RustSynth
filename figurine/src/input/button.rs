//! Linux debounces both transitions. Only a stable press generates an event.
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

#[cfg(target_os = "linux")]
mod gpio;
#[cfg(target_os = "linux")]
pub(crate) use gpio::ButtonInput;

// A stalled network command can leave old presses in the kernel queue.
const MAX_PRESS_AGE: Duration = Duration::from_millis(500);

fn listen<E>(
    stop: &AtomicBool,
    mut wait_for_press: impl FnMut() -> Result<Option<Duration>, E>,
    mut toggle: impl FnMut() -> controller::Result<()>,
) -> Result<(), E> {
    while !stop.load(Ordering::Relaxed) {
        let Some(age) = wait_for_press()? else {
            continue;
        };
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if age > MAX_PRESS_AGE {
            log::warn!("Ignoring stale button press ({age:?} old)");
            continue;
        }
        // Retrying could undo an accepted toggle if only its reply was lost.
        if let Err(error) = toggle() {
            log::warn!("Button command failed: {error}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_once_per_debounced_press_even_after_command_failure() {
        let mut events = [
            Ok(None),
            Ok(Some(Duration::ZERO)),
            Ok(None),
            Ok(None),
            Ok(Some(Duration::ZERO)),
            Err("GPIO lost"),
        ]
        .into_iter();
        let mut calls = 0;
        let result = listen(
            &AtomicBool::new(false),
            || events.next().unwrap(),
            || {
                calls += 1;
                if calls == 1 {
                    Err("reply lost".into())
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(result, Err("GPIO lost"));
        assert_eq!(calls, 2);
    }

    #[test]
    fn ignores_backlogged_presses_but_accepts_the_next_fresh_one() {
        let stale = MAX_PRESS_AGE + Duration::from_millis(1);
        let mut events = [stale, stale, MAX_PRESS_AGE].into_iter();
        let mut calls = 0;
        let result = listen(
            &AtomicBool::new(false),
            || events.next().map(Some).ok_or("done"),
            || {
                calls += 1;
                Ok(())
            },
        );
        assert_eq!(result, Err("done"));
        assert_eq!(calls, 1);
    }

    #[test]
    fn shutdown_while_waiting_discards_the_last_press() {
        let stop = AtomicBool::new(false);
        listen(
            &stop,
            || {
                stop.store(true, Ordering::Relaxed);
                Ok::<_, ()>(Some(Duration::ZERO))
            },
            || panic!("unexpected toggle"),
        )
        .unwrap();
    }
}
