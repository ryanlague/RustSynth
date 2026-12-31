//! A listing is a one-shot query and never changes playback or membership.
use crate::network::ConductorStream;
use engine::storage::{bands, characters, drum_kits, mixers, songs, sounds};
use protocol::catalog::Category;

impl super::Conductor {
    pub(super) fn available_songs(&self) -> Result<Vec<String>, String> {
        names(Category::Songs, self.owner())
    }
}

fn names(
    category: Category,
    owner: Option<engine::character::Character>,
) -> Result<Vec<String>, String> {
    match category {
        Category::Songs => owner.map_or_else(songs::names, |c| Ok(c.songs().to_vec())),
        Category::Mixers => mixers::names(),
        Category::Characters => characters::names(),
        Category::Sounds => sounds::names(),
        Category::DrumKits => drum_kits::names(),
        Category::Bands => bands::names(),
    }
}

pub(super) fn respond(
    mut stream: ConductorStream,
    category: Category,
    owner: Option<engine::character::Character>,
) -> super::Result<()> {
    protocol::catalog::reply(&mut stream, names(category, owner))?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use controller::Controller;
    use std::{os::unix::net::UnixStream, thread};

    #[test]
    fn controller_lists_each_category_over_a_fresh_connection() {
        let controller = Controller::with_connector(|| {
            let (client, mut server) = UnixStream::pair()?;
            thread::spawn(move || {
                let protocol::Request::List(category) =
                    protocol::Request::read(&mut server).unwrap()
                else {
                    panic!("expected list request")
                };
                respond(Box::new(server), category, None).unwrap();
            });
            Ok(Box::new(client))
        });
        for (category, expected) in [
            (Category::Songs, "hey_jude"),
            (Category::Characters, "Wren"),
            (Category::Sounds, "Marimba"),
            (Category::DrumKits, "acoustic"),
            (Category::Bands, "default"),
            (Category::Mixers, "hey_jude"),
        ] {
            let names = controller.list(category).unwrap();
            assert!(names.is_sorted());
            assert!(names.iter().any(|n| n == expected), "{category:?}");
        }
    }
}
