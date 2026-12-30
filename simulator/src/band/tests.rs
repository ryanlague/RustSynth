//! Exercise the real conductor, protocol and renderers without an audio device.
use super::*;
use figurine::status::PlaybackState;
use std::{thread::sleep, time::Duration};

fn start() -> Band {
    characters::install().unwrap();
    Band::new("ode_to_joy".into(), "Robin".parse().unwrap(), true).unwrap()
}

fn wait(band: &mut Band, check: impl Fn(&Band) -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        band.tick();
        if check(band) {
            return;
        }
        assert!(Instant::now() < end, "Timed out: {}", band.state());
        sleep(Duration::from_millis(15));
    }
}

fn settled(b: &Band) -> bool {
    b.command.is_none()
        && b.slots.iter().all(|s| {
            s.device.as_ref().is_some_and(|d| {
                let panel = d.snapshot();
                !panel.pending
                    && !panel.tracks.is_empty()
                    && panel
                        .status
                        .is_some_and(|s| s.connection == ConnectionState::Connected)
            })
        })
}
fn all_playing(b: &Band) -> bool {
    settled(b)
        && b.slots.iter().all(|s| {
            s.device
                .as_ref()
                .unwrap()
                .snapshot()
                .status
                .unwrap()
                .playback
                == PlaybackState::Playing
        })
}
fn press(band: &mut Band, id: u64, taps: u8) {
    for _ in 0..taps {
        for edge in ["down", "up"] {
            band.handle(Action::Button {
                id,
                edge: edge.into(),
            })
            .unwrap();
            sleep(Duration::from_millis(40));
        }
    }
}

#[test]
fn gesture_transport_and_song_selection() {
    let mut b = start();
    wait(&mut b, settled);
    press(&mut b, 1, 2);
    wait(&mut b, |b| b.song == "paper_lanterns" && settled(b));
    press(&mut b, 1, 3);
    wait(&mut b, |b| b.song == "ode_to_joy" && settled(b));
    press(&mut b, 1, 1);
    wait(&mut b, all_playing);
    b.handle(Action::Button {
        id: 1,
        edge: "down".into(),
    })
    .unwrap();
    wait(&mut b, |b| {
        b.state()["devices"][0]["hold"].as_u64().unwrap() > 0
    });
    assert!(all_playing(&b));
    b.handle(Action::Button {
        id: 1,
        edge: "up".into(),
    })
    .unwrap();
    wait(&mut b, |b| {
        settled(b) && b.state()["devices"][0]["playback"] == "Held"
    });
}

#[test]
fn full_band_link_loss_during_playback_and_power_cycle() {
    let mut b = start();
    wait(&mut b, settled);
    for id in 2..=LIMIT {
        b.handle(Action::Add {
            character: "Wren".into(),
        })
        .unwrap();
        press(&mut b, id as u64, 1);
    }
    assert!(
        b.handle(Action::Add {
            character: "Robin".into()
        })
        .is_err()
    );
    assert!(b.handle(Action::Remove { id: 1 }).is_err());
    wait(&mut b, settled);
    press(&mut b, 2, 1);
    wait(&mut b, all_playing);
    b.handle(Action::Link {
        id: 1,
        online: false,
    })
    .unwrap();
    wait(&mut b, |b| {
        b.slots[1..]
            .iter()
            .all(|s| s.device.as_ref().unwrap().snapshot().tracks.is_empty())
            && b.slots[0].device.as_ref().unwrap().snapshot().tracks.len() > 1
    });
    b.handle(Action::Link {
        id: 1,
        online: true,
    })
    .unwrap();
    wait(&mut b, all_playing);
    b.handle(Action::Power { id: 1, on: false }).unwrap();
    wait(&mut b, |b| b.slots.iter().all(|s| s.device.is_none()));
    b.handle(Action::Power { id: 1, on: true }).unwrap();
    wait(&mut b, settled);
}

#[test]
fn hot_join_battery_audio_failure_and_removal() {
    let mut b = start();
    wait(&mut b, settled);
    b.handle(Action::Play).unwrap();
    wait(&mut b, all_playing);
    let initial = b.slots[0].device.as_ref().unwrap().snapshot().tracks.len();
    b.handle(Action::Add {
        character: "Linnet".into(),
    })
    .unwrap();
    b.tick();
    assert_eq!(b.state()["devices"][1]["state"], "Off");
    assert!(b.slots[1].device.is_none());
    assert_eq!(
        b.slots[0].device.as_ref().unwrap().snapshot().tracks.len(),
        initial
    );
    press(&mut b, 2, 1);
    wait(&mut b, all_playing);
    let tracks = |b: &Band| b.slots[0].device.as_ref().unwrap().snapshot().tracks.len();
    assert!(tracks(&b) < initial);
    b.handle(Action::Battery { id: 2, percent: 10 }).unwrap();
    wait(&mut b, |b| {
        b.slots[1].device.as_ref().unwrap().snapshot().pixels[0] == [255, 90, 0]
    });
    b.handle(Action::Audio {
        id: 2,
        failed: true,
    })
    .unwrap();
    wait(&mut b, |b| {
        b.state()["devices"][1]["state"] == "Audio error"
    });
    b.handle(Action::ResetFaults).unwrap();
    wait(&mut b, all_playing);
    b.handle(Action::Battery { id: 2, percent: 0 }).unwrap();
    wait(&mut b, |b| {
        b.slots[1].device.is_none() && tracks(b) == initial
    });
    assert!(b.handle(Action::Power { id: 2, on: true }).is_err());
    b.handle(Action::Battery {
        id: 2,
        percent: 100,
    })
    .unwrap();
    b.handle(Action::Power { id: 2, on: true }).unwrap();
    wait(&mut b, all_playing);
    b.handle(Action::Remove { id: 2 }).unwrap();
    wait(&mut b, |b| tracks(b) == initial && all_playing(b));
}

#[test]
fn graceful_leave_then_reconnect_during_a_song_change() {
    let mut b = start();
    b.handle(Action::Add {
        character: "Wren".into(),
    })
    .unwrap();
    press(&mut b, 2, 1);
    wait(&mut b, settled);
    sleep(Duration::from_millis(500));
    b.tick();
    assert_eq!(b.state()["devices"][0]["playback"], "Ready");
    assert_eq!(b.state()["pending"], false);
    b.handle(Action::Play).unwrap();
    wait(&mut b, all_playing);
    b.handle(Action::Membership { id: 2, join: false }).unwrap();
    wait(&mut b, |b| {
        b.slots[1].device.is_none() && !b.state()["pending"].as_bool().unwrap()
    });
    assert_eq!(b.state()["devices"][1]["state"], "Disconnected");
    b.handle(Action::Song {
        name: "paper_lanterns".into(),
    })
    .unwrap();
    press(&mut b, 2, 1);
    wait(&mut b, |b| b.song == "paper_lanterns" && all_playing(b));
    assert_eq!(b.state()["devices"][1]["online"], true);
    b.handle(Action::Pause).unwrap();
    wait(&mut b, |b| {
        settled(b)
            && b.slots.iter().all(|s| {
                s.device
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .status
                    .unwrap()
                    .playback
                    == PlaybackState::Held
            })
    });
}

#[test]
fn invalid_requests_and_cancelled_gestures_have_no_effect() {
    let mut b = start();
    wait(&mut b, settled);
    assert!(b.handle(Action::Membership { id: 1, join: false }).is_err());
    assert!(
        b.handle(Action::Battery {
            id: 1,
            percent: 101
        })
        .is_err()
    );
    assert!(
        b.handle(Action::Add {
            character: "unknown!!".to_owned()
        })
        .is_err()
    );
    assert!(b.handle(Action::Power { id: 99, on: true }).is_err());
    for edge in ["down", "cancel"] {
        b.handle(Action::Button {
            id: 1,
            edge: edge.into(),
        })
        .unwrap();
    }
    sleep(Duration::from_millis(1050));
    assert_eq!(b.state()["devices"][0]["playback"], "Ready");
    assert_eq!(b.slots.len(), 1);
}

#[test]
fn long_hold_powers_off_only_the_local_player_and_tap_rejoins() {
    let mut b = start();
    b.add_bandmate("Wren".parse().unwrap(), true).unwrap();
    wait(&mut b, settled);
    b.handle(Action::Play).unwrap();
    wait(&mut b, all_playing);
    b.handle(Action::Button {
        id: 2,
        edge: "down".into(),
    })
    .unwrap();
    wait(&mut b, |b| {
        b.state()["devices"][1]["hold"].as_u64().unwrap() >= 50
    });
    assert!(all_playing(&b));
    assert_eq!(b.state()["devices"][1]["pixels"][0], json!([255, 96, 0]));
    wait(&mut b, |b| b.state()["devices"][1]["state"] == "Off");
    b.handle(Action::Button {
        id: 2,
        edge: "up".into(),
    })
    .unwrap();
    assert_eq!(b.state()["devices"][0]["playback"], "Playing");
    press(&mut b, 2, 1);
    wait(&mut b, all_playing);
    b.handle(Action::Button {
        id: 1,
        edge: "down".into(),
    })
    .unwrap();
    wait(&mut b, |b| {
        !b.slots[0].power && b.slots.iter().all(|s| s.device.is_none())
    });
    b.handle(Action::Button {
        id: 1,
        edge: "up".into(),
    })
    .unwrap();
    press(&mut b, 1, 1);
    wait(&mut b, settled);
}

#[test]
fn tap_flashes_only_the_pressed_ring_before_playback() {
    let mut b = start();
    b.add_bandmate("Wren".parse().unwrap(), true).unwrap();
    wait(&mut b, settled);
    let white = |slot: &Slot| {
        slot.device
            .as_ref()
            .unwrap()
            .snapshot()
            .pixels
            .iter()
            .all(|p| *p == [255; 3])
    };
    b.handle(Action::Button {
        id: 2,
        edge: "down".into(),
    })
    .unwrap();
    wait(&mut b, |b| white(&b.slots[1]));
    assert!(!white(&b.slots[0]));
    assert_eq!(b.state()["devices"][0]["playback"], "Ready");
    b.handle(Action::Button {
        id: 2,
        edge: "up".into(),
    })
    .unwrap();
    wait(&mut b, |b| !white(&b.slots[1]));
    wait(&mut b, |b| {
        assert!(!white(&b.slots[1]), "unexpected second flash");
        all_playing(b)
    });
    assert!(!white(&b.slots[1]));
}

#[test]
fn bandmate_skips_finish_the_sweep_at_the_shared_audio_deadline() {
    let mut b = start();
    b.add_bandmate("Wren".parse().unwrap(), true).unwrap();
    wait(&mut b, settled);
    b.handle(Action::Play).unwrap();
    wait(&mut b, all_playing);
    let panel = |b: &Band| b.slots[1].device.as_ref().unwrap().snapshot();
    for (taps, next) in [(2, "paper_lanterns"), (3, "ode_to_joy")] {
        let outgoing = b.song.clone();
        press(&mut b, 2, taps);
        wait(&mut b, |b| {
            panel(b)
                .status
                .unwrap()
                .song_at
                .is_some_and(|at| at > Instant::now())
        });
        let deadline = panel(&b).status.unwrap().song_at.unwrap();
        wait(&mut b, |_| {
            deadline.saturating_duration_since(Instant::now()) < Duration::from_millis(150)
        });
        let sweeping = |b: &Band| {
            let pixels = panel(b).pixels;
            pixels.iter().any(|pixel| *pixel != pixels[0])
        };
        assert!(sweeping(&b));
        assert_eq!(b.song, outgoing);
        wait(&mut b, |b| b.song == next && all_playing(b) && !sweeping(b));
        assert!(Instant::now() >= deadline);
        assert!(deadline.elapsed() < Duration::from_millis(200));
    }
}
