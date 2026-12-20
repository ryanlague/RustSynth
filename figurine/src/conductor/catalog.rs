//! A listing is a one-shot query and never changes playback or membership.
use crate::network::ConductorStream;
use rust_synth_engine::storage::{bands, characters, drum_kits, mixers, songs, sounds};

fn names(category: protocol::catalog::Category) -> Result<Vec<String>, String> {
    match category {
        protocol::catalog::Category::Songs => songs::names(),
        protocol::catalog::Category::Mixers => mixers::names(),
        protocol::catalog::Category::Characters => characters::names(),
        protocol::catalog::Category::Sounds => sounds::names(),
        protocol::catalog::Category::DrumKits => drum_kits::names(),
        protocol::catalog::Category::Bands => bands::names(),
    }
}

pub(super) fn respond(
    mut stream: ConductorStream,
    category: protocol::catalog::Category,
) -> super::Result<()> {
    protocol::catalog::reply(&mut stream, names(category))?;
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
                respond(Box::new(server), category).unwrap();
            });
            Ok(Box::new(client))
        });
        for (category, expected) in [
            (protocol::catalog::Category::Songs, "hey_jude"),
            (protocol::catalog::Category::Characters, "Wren"),
            (protocol::catalog::Category::Sounds, "Marimba"),
            (protocol::catalog::Category::DrumKits, "acoustic"),
            (protocol::catalog::Category::Bands, "default"),
            (protocol::catalog::Category::Mixers, "hey_jude"),
        ] {
            let names = controller.list(category).unwrap();
            assert!(names.is_sorted());
            assert!(names.iter().any(|n| n == expected), "{category:?}");
        }
    }
}
