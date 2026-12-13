//! A listing is a one-shot query and never changes playback or membership.
use crate::network::Stream;
use protocol::catalog::{self, Category};
use rust_synth_engine::storage::{bands, characters, drum_kits, mixers, songs, sounds};

fn names(category: Category) -> Result<Vec<String>, String> {
    match category {
        Category::Songs => songs::names(),
        Category::Mixers => mixers::names(),
        Category::Characters => characters::names(),
        Category::Sounds => sounds::names(),
        Category::DrumKits => drum_kits::names(),
        Category::Bands => bands::names(),
    }
}

pub(super) fn respond(mut stream: Stream) -> super::Result<()> {
    let result = Category::read(&mut stream)
        .map_err(|e| e.to_string())
        .and_then(names);
    catalog::reply(&mut stream, result)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use controller::Controller;
    use std::{io::Read, os::unix::net::UnixStream, thread};

    #[test]
    fn controller_lists_each_category_over_a_fresh_connection() {
        let controller = Controller::with_connector(|| {
            let (client, mut server) = UnixStream::pair()?;
            thread::spawn(move || {
                let mut greeting = [0; 6];
                server.read_exact(&mut greeting).unwrap();
                assert_eq!(&greeting, catalog::GREETING);
                respond(Box::new(server)).unwrap();
            });
            Ok(Box::new(client))
        });
        for (category, expected) in [
            (Category::Songs, "hey_jude"),
            (Category::Characters, "Wren"),
            (Category::Sounds, "marimba"),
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
