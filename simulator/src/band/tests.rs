//! Exercise the real conductor, protocol and renderers without an audio device.
use super::*;
use figurine::status::PlaybackState;
use std::{thread::sleep, time::Duration};

fn start() -> Band {
    characters::install().unwrap();
    // Tests that refer to player 1 need Robin to finish discovery before adding anyone.
    let mut band = Band::new("ode_to_joy".into(), "Robin".parse().unwrap(), true).unwrap();
    wait(&mut band, |b| settled(b) && b.leader == Some(1));
    band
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
        all_playing(b) && b.state()["devices"][0]["hold"] == 0
    });
}

#[test]
fn full_band_link_loss_during_playback_and_power_cycle() {
    let mut b = start();
    for id in 2..=MAX_BAND_MEMBERS {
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

    wait(&mut b, settled);
    press(&mut b, 2, 1);
    wait(&mut b, all_playing);
    b.handle(Action::Link {
        id: 1,
        online: false,
    })
    .unwrap();
    wait(&mut b, |b| {
        b.leader.is_some_and(|id| id != 1)
            && b.slots[1..].iter().all(|s| {
                s.device
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .status
                    .is_some_and(|v| v.playback == PlaybackState::Ready)
            })
    });
    b.handle(Action::Link {
        id: 1,
        online: true,
    })
    .unwrap();
    wait(&mut b, settled);
    b.handle(Action::Power { id: 1, on: false }).unwrap();
    wait(&mut b, |b| b.slots[0].device.is_none());
    b.handle(Action::Power { id: 1, on: true }).unwrap();
    wait(&mut b, settled);
}

#[test]
fn hot_join_battery_audio_failure_and_removal() {
    let mut b = start();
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
        let pixels = b.slots[1].device.as_ref().unwrap().snapshot().pixels;
        let (right, left) = pixels.split_at(pixels.len() / 2);
        right.iter().all(|&[r, g, b]| r == 255 && g > 200 && b == 0)
            && left.iter().all(|&[r, g, b]| b > g && g > r)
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
        b.slots[1]
            .device
            .as_ref()
            .unwrap()
            .snapshot()
            .tracks
            .is_empty()
            && !b.state()["pending"].as_bool().unwrap()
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
    assert!(b.handle(Action::Remove { id: 1 }).is_err());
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
        b.slots[0].device.is_none()
            && b.leader == Some(2)
            && b.state()["devices"][1]["playback"] == "Ready"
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

fn edge(b: &mut Band, id: u64, edge: &str) {
    b.handle(Action::Button {
        id,
        edge: edge.into(),
    })
    .unwrap();
}

#[test]
fn manual_transfer_keeps_the_session_then_losing_the_leader_rewinds() {
    let mut b = start();
    b.add_bandmate("Wren".parse().unwrap(), true).unwrap();
    wait(&mut b, settled);
    let host = b.air.current().unwrap();
    let controller = Controller::new(host.1);
    assert!(controller.transfer_leadership(99).is_err());
    controller.tempo(85).unwrap();
    controller.play().unwrap();
    wait(&mut b, all_playing);
    let before = b.state();
    press(&mut b, 2, 1);
    edge(&mut b, 2, "down");
    wait(&mut b, |b| {
        b.state()["devices"][1]["hold"].as_u64().unwrap() > 15
    });
    assert_eq!(
        b.state()["devices"][1]["pixels"][0],
        json!(figurine::status::ring::CONDUCTOR_COLOR)
    );
    wait(&mut b, |b| b.leader == Some(2));
    edge(&mut b, 2, "up");
    assert_eq!(b.air.current(), Some(host));
    assert!(all_playing(&b));
    let after = b.state();
    for i in 0..2 {
        assert_eq!(
            before["devices"][i]["tracks"],
            after["devices"][i]["tracks"]
        );
        assert!(
            after["devices"][i]["beat"].as_f64().unwrap()
                > before["devices"][i]["beat"].as_f64().unwrap()
        );
    }
    let status = controller.status().unwrap();
    assert!(
        status
            .lines()
            .any(|line| line.contains("Wren") && line.contains("Conductor"))
    );
    assert!(status.contains("Tempo: 85%"));
    controller.transfer_leadership(1).unwrap();
    wait(&mut b, |b| {
        b.leader == Some(1) && !b.state()["devices"][1]["leader"].as_bool().unwrap()
    });
    controller.transfer_leadership(2).unwrap();
    wait(&mut b, |b| b.leader == Some(2));
    b.handle(Action::Power { id: 2, on: false }).unwrap();
    wait(&mut b, |b| {
        b.leader == Some(1) && b.state()["devices"][0]["playback"] == "Ready"
    });
    assert_eq!(b.state()["devices"][0]["beat"], 0.);
    let status = controller.status().unwrap();
    assert!(status.contains("Playback: Stopped") && status.contains("Tempo: 85%"));
    controller.play().unwrap();
    wait(&mut b, |b| b.state()["devices"][0]["playback"] == "Playing");
}

#[test]
fn wake_consumes_the_whole_group_and_offline_hold_still_works() {
    let mut b = start();
    b.add_bandmate("Wren".parse().unwrap(), false).unwrap();
    press(&mut b, 2, 3);
    wait(&mut b, settled);
    sleep(Duration::from_millis(650));
    assert_eq!(b.state()["devices"][0]["playback"], "Ready");
    assert_eq!(b.song, "ode_to_joy");
    b.handle(Action::Link {
        id: 2,
        online: false,
    })
    .unwrap();
    wait(&mut b, |b| b.state()["devices"][1]["state"] == "Offline");
    edge(&mut b, 2, "down");
    wait(&mut b, |b| b.state()["devices"][1]["state"] == "Off");
    assert_eq!(b.leader, Some(1));
}

#[test]
fn host_loss_recovers_last_confirmed_song_and_tempo() {
    let mut b = start();
    b.add_bandmate("Linnet".parse().unwrap(), true).unwrap();
    wait(&mut b, settled);
    let host = b.air.current().unwrap();
    let controller = Controller::new(host.1);
    controller.tempo(90).unwrap();
    controller.change_song("paper_lanterns").unwrap();
    wait(&mut b, |b| b.song == "paper_lanterns" && settled(b));
    controller.play().unwrap();
    wait(&mut b, all_playing);
    b.handle(Action::Power { id: 1, on: false }).unwrap();
    wait(&mut b, |b| {
        b.leader == Some(2) && b.state()["devices"][1]["playback"] == "Ready"
    });
    let status = Controller::new(b.air.current().unwrap().1)
        .status()
        .unwrap();
    for line in ["Song: paper_lanterns", "Tempo: 90%", "Playback: Stopped"] {
        assert!(status.contains(line), "{status}");
    }
    b.handle(Action::Power { id: 1, on: true }).unwrap();
    wait(&mut b, settled);
    assert_eq!(b.leader, Some(2));
    press(&mut b, 1, 1);
    wait(&mut b, all_playing);
}

#[test]
fn conductor_loss_cancels_a_song_change() {
    check_interrupted_change(|controller| controller.change_song("paper_lanterns").unwrap());
}
#[test]
fn conductor_loss_cancels_a_tempo_change() {
    check_interrupted_change(|controller| controller.tempo(150).unwrap());
}

fn check_interrupted_change(schedule: impl FnOnce(Controller)) {
    let mut b = start();
    b.add_bandmate("Wren".parse().unwrap(), true).unwrap();
    wait(&mut b, settled);
    let controller = Controller::new(b.air.current().unwrap().1);
    controller.transfer_leadership(2).unwrap();
    controller.tempo(75).unwrap();
    controller.play().unwrap();
    wait(&mut b, all_playing);
    schedule(controller.at(controller::Schedule::LoopBoundary));
    wait(&mut b, |b| b.host_snapshot().1.pending);
    let start = Instant::now();
    b.handle(Action::Power { id: 2, on: false }).unwrap();
    wait(&mut b, |b| {
        b.leader == Some(1)
            && !b.host_snapshot().1.pending
            && b.state()["devices"][0]["playback"] == "Ready"
    });
    assert!(start.elapsed() < Duration::from_secs(4));
    let status = controller.status().unwrap();
    for line in ["Song: ode_to_joy", "Playback: Stopped", "Tempo: 75%"] {
        assert!(status.contains(line), "{status}");
    }
    controller.play().unwrap();
    wait(&mut b, |b| b.state()["devices"][0]["playback"] == "Playing");
}

#[test]
fn ring_colors_follow_leadership_without_interrupting_playback() {
    let mut b = start();
    b.add_bandmate("Wren".parse().unwrap(), true).unwrap();
    wait(&mut b, settled);
    b.handle(Action::Play).unwrap();
    wait(&mut b, all_playing);
    let role_color = |b: &Band, i: usize, leader: bool| {
        b.slots[i]
            .device
            .as_ref()
            .unwrap()
            .snapshot()
            .pixels
            .iter()
            .all(|&[r, g, b]| {
                if leader {
                    g > b && b > r
                } else {
                    b > g && g > r
                }
            })
    };
    wait(&mut b, |b| {
        role_color(b, 0, true) && role_color(b, 1, false)
    });
    Controller::new(b.air.current().unwrap().1)
        .transfer_leadership(2)
        .unwrap();
    wait(&mut b, |b| {
        role_color(b, 1, true) && role_color(b, 0, false)
    });
    assert!(all_playing(&b));
}

#[test]
fn charging_while_off_never_wakes_a_figurine() {
    let mut slot = Slot::new(2, "Wren".parse().unwrap(), false);
    slot.set_battery(0);
    slot.set_charging(true);
    let now = Instant::now();
    let pixel = |s: &Slot, time| s.view(false, time)["pixels"][0].clone();
    assert_ne!(pixel(&slot, 0.), pixel(&slot, 1.));
    slot.tick_battery(now + Duration::from_secs(4));
    assert_eq!(slot.battery.percent, 4);
    slot.set_charging(true);
    slot.tick_battery(now + Duration::from_secs(5));
    assert_eq!(slot.battery.percent, 5);
    slot.set_charging(false);
    slot.tick_battery(now + Duration::from_secs(60));
    assert_eq!(slot.battery.percent, 5);
    assert_eq!(pixel(&slot, 0.), json!([0, 0, 0]));
    slot.set_charging(true);
    slot.tick_battery(Instant::now() + Duration::from_secs(120));
    assert_eq!(slot.battery.percent, 100);
    assert_eq!(pixel(&slot, 0.), pixel(&slot, 1.));
    assert_eq!(pixel(&slot, 0.)[1], 255);
    assert!(!slot.power);
}

#[test]
fn charging_replaces_low_battery_warning_without_stopping_playback() {
    let mut b = start();
    b.handle(Action::Play).unwrap();
    wait(&mut b, all_playing);
    b.handle(Action::Battery { id: 1, percent: 5 }).unwrap();
    b.handle(Action::Charging { id: 1, on: true }).unwrap();
    wait(&mut b, |b| {
        let pixels = b.slots[0].device.as_ref().unwrap().snapshot().pixels;
        // The charging arc is greener than the mint conductor ring.
        let [_, green, blue] = pixels[0];
        let [r, g, b] = pixels[12];
        blue < green / 2 && g > b && b > r && pixels[12] == pixels[18]
    });
    assert!(all_playing(&b));
    b.handle(Action::ResetFaults).unwrap();
    assert_eq!(b.state()["devices"][0]["charging"], true);
    assert_eq!(b.state()["devices"][0]["lowBattery"], false);
    b.handle(Action::Pause).unwrap();
    wait(&mut b, |b| {
        settled(b) && b.state()["devices"][0]["playback"] == "Held"
    });
    assert_eq!(b.state()["devices"][0]["charging"], true);
    b.handle(Action::Play).unwrap();
    wait(&mut b, all_playing);
    b.handle(Action::Charging { id: 1, on: false }).unwrap();
    wait(&mut b, |b| {
        let pixel = b.slots[0].device.as_ref().unwrap().snapshot().pixels[11];
        matches!(pixel, [255, _, 0])
    });
    assert!(all_playing(&b));
}

#[test]
fn playback_drain_only_powers_down_the_selected_bandmate() {
    let mut b = start();
    b.add_bandmate("Wren".parse().unwrap(), true).unwrap();
    wait(&mut b, settled);
    b.handle(Action::Drain { id: 2, on: true }).unwrap();
    b.handle(Action::Play).unwrap();
    wait(&mut b, all_playing);
    b.handle(Action::Battery { id: 2, percent: 11 }).unwrap();
    assert_eq!(b.state()["devices"][1]["lowBattery"], false);
    let now = Instant::now();
    for slot in &mut b.slots {
        slot.tick_battery(now + Duration::from_secs(1));
    }
    let devices = &b.state()["devices"];
    assert_eq!(devices[0]["battery"], 100);
    assert_eq!(devices[0]["drain"], false);
    assert_eq!(devices[1]["battery"], 10);
    assert_eq!(devices[1]["lowBattery"], true);
    b.slots[1].tick_battery(now + Duration::from_secs(11));
    wait(&mut b, |b| b.slots[1].device.is_none());
    let devices = &b.state()["devices"];
    assert_eq!(devices[1]["state"], "Off");
    assert_eq!(devices[1]["battery"], 0);
    assert_eq!(devices[0]["playback"], "Playing");
}
