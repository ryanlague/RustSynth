use super::*;
use controller::{Category, Schedule};

fn pair() -> Band {
    let mut band = Band::new(
        "fur_elise".into(),
        "Linnet".parse().unwrap(),
        true,
        Network::isolated().unwrap(),
        false,
        None,
    )
    .unwrap();
    wait(&mut band, |b| settled(b) && b.leader == Some(1));
    band.add_bandmate("Thrush".parse().unwrap(), true).unwrap();
    wait(&mut band, settled);
    band
}

fn has_track(band: &Band, slot: usize, track: u8) -> bool {
    band.slots[slot]
        .device
        .as_ref()
        .unwrap()
        .snapshot()
        .tracks
        .iter()
        .any(|(id, _)| *id == track)
}

#[test]
fn duplicate_characters_give_the_lead_to_the_actual_conductor() {
    let mut band = pair();
    band.add_bandmate("Linnet".parse().unwrap(), true).unwrap();
    wait(&mut band, settled);
    assert!(has_track(&band, 0, 2));
    band.controller().unwrap().transfer_leadership(3).unwrap();
    wait(&mut band, |b| settled(b) && b.leader == Some(3));
    assert!(has_track(&band, 2, 2));
    assert!(!has_track(&band, 0, 2));
}

#[test]
fn only_the_leaders_catalog_is_available_and_everyone_plays() {
    let mut band = pair();
    let controls = band.controller().unwrap();
    assert_eq!(
        controls.list(Category::Songs).unwrap(),
        ["fur_elise", "bwv_847"]
    );
    assert!(controls.change_song("night_drive").is_err());
    controls.previous_song().unwrap();
    wait(&mut band, |b| b.song == "bwv_847");
    assert!(has_track(&band, 0, 1));
    controls.next_song().unwrap();
    wait(&mut band, |b| b.song == "fur_elise");
    controls.play().unwrap();
    wait(&mut band, all_playing);
    controls
        .at(Schedule::LoopBoundary)
        .change_song("bwv_847")
        .unwrap();
    wait(&mut band, |b| b.state()["pending"] == true);
    controls.transfer_leadership(2).unwrap();
    wait(&mut band, |b| {
        settled(b)
            && b.leader == Some(2)
            && b.song == "night_drive"
            && b.playback == Some(PlaybackState::Ready)
    });
    assert!(has_track(&band, 1, 6));
    assert_eq!(band.state()["ownedSongs"], json!(["night_drive"]));
    assert_eq!(controls.list(Category::Songs).unwrap(), ["night_drive"]);
    assert!(controls.change_song("fur_elise").is_err());
    controls.play().unwrap();
    wait(&mut band, all_playing);
    band.handle(Action::Power { id: 2, on: false }).unwrap();
    wait(&mut band, |b| {
        b.leader == Some(1) && b.song == "fur_elise" && b.playback == Some(PlaybackState::Ready)
    });
}

#[test]
fn transfer_discards_unconfirmed_tempo_and_host_loss_selects_the_new_hosts_song() {
    let mut band = pair();
    let controls = band.controller().unwrap();
    controls.tempo(85).unwrap();
    controls.play().unwrap();
    wait(&mut band, all_playing);
    controls.at(Schedule::LoopBoundary).tempo(150).unwrap();
    wait(&mut band, |b| b.state()["pending"] == true);
    controls.transfer_leadership(2).unwrap();
    wait(&mut band, |b| settled(b) && b.leader == Some(2));
    assert!(controls.status().unwrap().contains("Tempo: 85%"));
    controls.transfer_leadership(1).unwrap();
    wait(&mut band, |b| settled(b) && b.leader == Some(1));
    controls.play().unwrap();
    wait(&mut band, all_playing);
    band.handle(Action::Power { id: 1, on: false }).unwrap();
    wait(&mut band, |b| {
        b.slots[1].is_host()
            && b.leader == Some(2)
            && b.song == "night_drive"
            && b.playback == Some(PlaybackState::Ready)
    });
    assert!(band.controller().unwrap().change_song("fur_elise").is_err());
}

#[test]
fn nightingale_keeps_the_recording_when_a_pianist_joins_during_playback() {
    let mut band = Band::new(
        "twinkle".into(),
        "Nightingale".parse().unwrap(),
        true,
        Network::isolated().unwrap(),
        false,
        None,
    )
    .unwrap();
    wait(&mut band, settled);
    let controls = band.controller().unwrap();
    assert!(controls.tempo(85).is_err());
    controls.play().unwrap();
    wait(&mut band, all_playing);
    band.add_bandmate("Linnet".parse().unwrap(), true).unwrap();
    wait(&mut band, |b| settled(b) && all_playing(b));
    assert!(has_track(&band, 0, 1));
    assert!(!has_track(&band, 1, 1));
    assert!(has_track(&band, 1, 2));
}
