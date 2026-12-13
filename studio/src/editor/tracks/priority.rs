//! Band ranking is independent of the piano roll and mixer track order.
use super::*;

#[derive(Clone, Copy)]
struct DraggedTrack(u8);

fn featured(song: &Song) -> Vec<u8> {
    let mut tracks: Vec<_> = song
        .tracks
        .iter()
        .filter(|t| t.assignment_priority > 0)
        .collect();
    tracks.sort_by_key(|t| std::cmp::Reverse(t.assignment_priority));
    tracks.into_iter().map(|t| t.id).collect()
}

/// A gap in the original featured list, or None for normal family assignment.
fn move_track(song: &mut Song, id: u8, gap: Option<usize>) {
    let mut order = featured(song);
    let old = order.iter().position(|&item| item == id);
    if let Some(i) = old {
        order.remove(i);
    }
    if let Some(i) = gap {
        let target = i - usize::from(old.is_some_and(|from| from < i));
        if old == Some(target) {
            return;
        }
        order.insert(target, id);
    } else if old.is_none() {
        return;
    }
    for track in &mut song.tracks {
        track.assignment_priority = order
            .iter()
            .rev()
            .position(|&item| item == track.id)
            .map_or(0, |i| (i + 1) as u8);
    }
}

pub(super) fn show(ui: &mut egui::Ui, open: &mut bool, song: &mut Song, index: usize) {
    let order = featured(song);
    let id = song.tracks[index].id;
    ui.horizontal(|ui| {
        if ui.button("Band priority").clicked() {
            *open = true;
        }
        let family = song
            .track_instrument(id)
            .unwrap()
            .instrument_type()
            .family
            .name();
        let status = order
            .iter()
            .position(|&item| item == id)
            .map_or_else(|| "Normal".to_owned(), |i| format!("Featured #{}", i + 1));
        ui.label(format!("{status} · {family}"));
    });
    if !*open {
        return;
    }
    let modal = egui::Modal::new("band_priority".into()).show(ui.ctx(), |ui| {
        ui.set_width(350.);
        ui.heading("Band priority");
        ui.label("Drag tracks into order. The conductor gives the top featured tracks separate players first.");
        egui::ScrollArea::vertical()
            .max_height(ui.ctx().content_rect().height() * 0.55)
            .show(ui, |ui| {
                let normal = song.tracks.iter().filter(|t| t.assignment_priority == 0).map(|t| t.id);
                let featured_move = section(ui, song, "Featured", order.iter().copied(), None);
                let normal_move = section(ui, song, "Normal · by instrument family", normal, Some(order.len()));
                if let Some((id, gap)) = featured_move.or(normal_move) {
                    move_track(song, id, gap);
                }
            });
        ui.separator();
        ui.button("Done").clicked()
    });
    if modal.inner || modal.should_close() {
        *open = false;
    }
}

/// The button in each row moves the track to the other section.
fn section(
    ui: &mut egui::Ui,
    song: &Song,
    title: &str,
    ids: impl Iterator<Item = u8>,
    button_target: Option<usize>,
) -> Option<(u8, Option<usize>)> {
    let ranked = button_target.is_none();
    let title = egui::RichText::new(title).color(ACCENT).strong();
    let header = ui.add_sized([ui.available_width(), 26.], egui::Label::new(title));
    let mut change = drop_target(&header, false).map(|id| (id, ranked.then_some(0)));
    for (i, id) in ids.enumerate() {
        let label = song.track_instrument(id).unwrap().label();
        let row = ui
            .horizontal(|ui| {
                ui.dnd_drag_source(ui.id().with(id), DraggedTrack(id), |ui| {
                    let text = egui::Label::new(format!("☰   {id} · {label}"))
                        .truncate()
                        .halign(egui::Align::LEFT);
                    ui.add_sized([245., 25.], text);
                });
                if ui
                    .small_button(if ranked { "Normal" } else { "Feature" })
                    .clicked()
                {
                    change = Some((id, button_target));
                }
            })
            .response;
        let below = ranked
            && ui
                .ctx()
                .pointer_interact_pos()
                .is_some_and(|pos| pos.y > row.rect.center().y);
        if let Some(id) = drop_target(&row, below) {
            change = Some((id, ranked.then_some(i + usize::from(below))));
        }
    }
    change
}

fn drop_target(row: &egui::Response, below: bool) -> Option<u8> {
    row.dnd_hover_payload::<DraggedTrack>()?;
    let y = if below {
        row.rect.bottom()
    } else {
        row.rect.top()
    };
    row.ctx
        .layer_painter(row.layer_id)
        .hline(row.rect.x_range(), y, (2., ACCENT));
    row.dnd_release_payload::<DraggedTrack>().map(|item| item.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_parts_in_and_out_of_featured_keeps_mixer_order() {
        let mut song = storage::songs::get("fur_elise").unwrap();
        let ids = |song: &Song| song.tracks.iter().map(|t| t.id).collect::<Vec<_>>();
        let before = ids(&song);
        assert_eq!(featured(&song), [2, 1, 6]);
        move_track(&mut song, 2, Some(3));
        assert_eq!(featured(&song), [1, 6, 2]);
        move_track(&mut song, 6, None);
        assert_eq!(featured(&song), [1, 2]);
        move_track(&mut song, 4, Some(1));
        assert_eq!(featured(&song), [1, 4, 2]);
        assert_eq!(ids(&song), before);
    }
}
