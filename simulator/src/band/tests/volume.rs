use super::*;

#[test]
fn live_levels_follow_devices_across_rejoins_and_host_loss() {
    let mut b = start();
    let controller = b.controller().unwrap();
    assert!(controller.player_volume(2, 50).is_err());
    assert!(controller.volume(101).is_err());
    controller.volume(80).unwrap();
    controller.volume_limit(60).unwrap();
    b.add_bandmate("Robin".parse().unwrap(), true).unwrap();
    wait(&mut b, |b| {
        settled(b) && b.slots.iter().all(|s| s.volume.levels().gain() == 0.6)
    });
    assert!(
        controller
            .status()
            .unwrap()
            .contains("Master volume: 80% (limit 60%)")
    );
    controller.play().unwrap();
    wait(&mut b, all_playing);
    b.handle(Action::PlayerVolume { id: 2, percent: 50 })
        .unwrap();
    wait(&mut b, |b| {
        all_playing(b) && b.slots[1].volume.levels().gain() == 0.3
    });
    assert_eq!(b.slots[0].volume.levels().gain(), 0.6);
    assert!(b.handle(Action::MasterVolume { percent: 101 }).is_err());
    b.handle(Action::MasterVolume { percent: 0 }).unwrap();
    let state = b.state();
    assert_eq!(state["pending"], false);
    assert_eq!(state["busy"], true);
    wait(&mut b, |b| {
        all_playing(b) && b.slots.iter().all(|s| s.volume.levels().gain() == 0.)
    });
    b.handle(Action::Power { id: 2, on: false }).unwrap();
    wait(&mut b, |b| b.slots[1].device.is_none());
    controller.volume(40).unwrap();
    b.handle(Action::Power { id: 2, on: true }).unwrap();
    wait(&mut b, |b| {
        all_playing(b) && b.slots[1].volume.levels().gain() == 0.2
    });
    b.handle(Action::Power { id: 1, on: false }).unwrap();
    wait(&mut b, |b| {
        b.leader == Some(2) && b.state()["transportId"] == 2 && b.controller().is_ok()
    });
    assert!(
        b.controller()
            .unwrap()
            .status()
            .unwrap()
            .contains("Master volume: 40% (limit 60%)")
    );
    assert_eq!(b.state()["devices"][1]["volume"], 50);
}
