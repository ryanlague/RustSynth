//! Exercise discovery with real UDP and TCP, confined to loopback.
use super::*;
use figurine::{Figurine, Role, input::ButtonInput, network::ExistingNetwork};
use std::sync::{Arc, mpsc};

#[test]
fn independent_simulators_share_one_band_and_recover_after_host_loss() {
    let mut host = start();
    let mut guest = Band::new(
        "paper_lanterns".into(),
        "Wren".parse().unwrap(),
        true,
        host.network,
        true,
        None,
    )
    .unwrap();
    wait(&mut guest, |b| settled(b) && b.song == "ode_to_joy");
    assert!(!guest.slots[0].is_host());
    guest.handle(Action::Play).unwrap();
    wait(&mut host, all_playing);
    wait(&mut guest, all_playing);
    host.handle(Action::Song {
        name: "paper_lanterns".into(),
    })
    .unwrap();
    wait(&mut guest, |b| b.song == "paper_lanterns");
    guest
        .handle(Action::Link {
            id: 1,
            online: false,
        })
        .unwrap();
    assert!(guest.state()["transportId"].is_null());
    assert!(guest.handle(Action::Stop).is_err());
    wait(&mut guest, |b| {
        b.slots[0]
            .device
            .as_ref()
            .unwrap()
            .status()
            .is_some_and(|s| s.connection == ConnectionState::Connecting)
    });
    guest
        .handle(Action::Link {
            id: 1,
            online: true,
        })
        .unwrap();
    wait(&mut guest, all_playing);
    guest.add_bandmate("Linnet".parse().unwrap(), true).unwrap();
    wait(&mut guest, all_playing);
    guest
        .handle(Action::Link {
            id: 1,
            online: false,
        })
        .unwrap();
    assert_eq!(guest.state()["transportId"], 2);
    // The remaining player must see the redistribution finish before sending Stop.
    wait(&mut guest, |b| b.state()["pending"] == true);
    assert!(guest.handle(Action::Stop).is_err());
    wait(&mut guest, |b| b.state()["pending"] == false);
    guest.handle(Action::Stop).unwrap();
    wait(&mut guest, |b| {
        b.command.is_none() && b.playback == Some(PlaybackState::Ready)
    });
    wait(&mut host, |b| b.playback == Some(PlaybackState::Ready));
    drop(host);
    wait(&mut guest, |b| {
        b.leader == Some(2) && b.slots[1].is_host() && b.slots[1].connected_device().is_some()
    });
    assert_eq!(guest.song, "paper_lanterns");
    guest.handle(Action::Play).unwrap();
    wait(&mut guest, |b| b.playback == Some(PlaybackState::Playing));
}

// A second runtime with no simulated radio, panel, or discovery logic.
// Only its speaker and the source of the switch edges are replaced.
#[test]
fn plain_figurine_and_simulator_take_turns_leading_and_hosting() {
    let mut band = start();
    let connector = band.network.connector();
    let (button, input) = ButtonInput::channel();
    let (tx, rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let device = Figurine::new(
                "Wren".parse().unwrap(),
                Box::new(ExistingNetwork),
                Box::new(connector),
                Box::new(input),
            )
            .with_unrestricted(true)
            .with_audio(Arc::new(|| Ok(Box::new(crate::device::Silent))));
            tx.send((device.controller(), device.exit_callback()))
                .unwrap();
            device
                .run(Role::Auto {
                    song: Some("paper_lanterns".into()),
                })
                .map_err(|e| e.to_string())
        })
        .unwrap();
    let (controls, exit) = rx.recv().unwrap();
    struct Shutdown(figurine::input::ExitCallback);
    impl Drop for Shutdown {
        fn drop(&mut self) {
            (self.0)();
        }
    }
    let shutdown = Shutdown(exit);
    wait(&mut band, |b| {
        settled(b) && controls.status().is_ok_and(|s| s.contains("Wren"))
    });
    band.handle(Action::Play).unwrap();
    wait(&mut band, all_playing);

    for edge in [Edge::Down, Edge::Up, Edge::Down] {
        button.send(edge).unwrap();
        sleep(Duration::from_millis(40));
    }
    wait(&mut band, |b| b.leader.is_none() && all_playing(b));
    button.send(Edge::Up).unwrap();
    assert!(band.slots[0].is_host());
    assert!(
        controls
            .status()
            .unwrap()
            .lines()
            .any(|l| l.contains("Wren") && l.contains("Conductor"))
    );

    press(&mut band, 1, 1);
    edge(&mut band, 1, "down");
    wait(&mut band, |b| b.leader == Some(1) && all_playing(b));
    edge(&mut band, 1, "up");

    // The unwrapped device takes over with the last confirmed song, not its fallback.
    band.handle(Action::Power { id: 1, on: false }).unwrap();
    wait(&mut band, |b| {
        b.slots[0].device.is_none()
            && controls.status().is_ok_and(|s| {
                s.contains("Song: ode_to_joy")
                    && s.contains("Playback: Stopped")
                    && !s.contains("Robin")
            })
    });
    band.handle(Action::Power { id: 1, on: true }).unwrap();
    wait(&mut band, |b| settled(b) && !b.slots[0].is_host());
    let toolbar = band.controller().unwrap();
    toolbar.play().unwrap();
    wait(&mut band, all_playing);

    drop(shutdown);
    worker.join().unwrap().unwrap();
    assert!(controls.status().is_err());
    wait(&mut band, |b| {
        settled(b)
            && b.slots[0].is_host()
            && b.leader == Some(1)
            && b.playback == Some(PlaybackState::Ready)
    });
    toolbar.play().unwrap();
    wait(&mut band, all_playing);
}

#[test]
fn simultaneous_boots_converge_and_private_bands_stay_separate() {
    characters::install().unwrap();
    let mut first = Band::new(
        "ode_to_joy".into(),
        "Robin".parse().unwrap(),
        true,
        Network::isolated().unwrap(),
        true,
        None,
    )
    .unwrap();
    let mut second = Band::new(
        "paper_lanterns".into(),
        "Linnet".parse().unwrap(),
        true,
        Network::isolated().unwrap(),
        true,
        None,
    )
    .unwrap();
    for band in [&mut first, &mut second] {
        for name in ["Wren", "Robin"] {
            band.add_bandmate(name.parse().unwrap(), true).unwrap();
        }
        band.tick();
    }
    for band in [&mut first, &mut second] {
        wait(band, |b| settled(b) && b.leader.is_some());
        assert_eq!(band.slots.iter().filter(|s| s.is_host()).count(), 1);
        assert_eq!(
            band.state()["devices"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|d| d["leader"] == true)
                .count(),
            1
        );
    }
    first.handle(Action::Play).unwrap();
    wait(&mut first, all_playing);
    second.tick();
    assert_eq!(second.playback, Some(PlaybackState::Ready));
    assert_eq!(second.song, "paper_lanterns");
}

#[test]
fn rapid_radio_reset_requires_a_fresh_session() {
    let mut band = start();
    band.handle(Action::Play).unwrap();
    wait(&mut band, all_playing);
    for online in [false, true] {
        band.handle(Action::Link { id: 1, online }).unwrap();
    }
    assert!(band.controller().is_err());
    wait(&mut band, |b| {
        settled(b) && b.playback == Some(PlaybackState::Ready)
    });
    band.handle(Action::Play).unwrap();
    wait(&mut band, all_playing);
}

#[test]
fn radio_loss_clears_the_previous_sessions_queued_song() {
    let mut band = start();
    band.handle(Action::Play).unwrap();
    wait(&mut band, all_playing);
    band.controller()
        .unwrap()
        .at(controller::Schedule::LoopBoundary)
        .change_song("paper_lanterns")
        .unwrap();
    wait(&mut band, |b| b.state()["queued"] == "paper_lanterns");

    band.handle(Action::Link {
        id: 1,
        online: false,
    })
    .unwrap();
    let panel = band.slots[0].device.as_ref().unwrap().snapshot();
    assert!(panel.tracks.is_empty());
    assert!(panel.queued.is_none());
    assert!(!panel.pending);
    assert_eq!(band.song, "ode_to_joy");
}
