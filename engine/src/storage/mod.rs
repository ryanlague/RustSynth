//! JSON storage shared by Studio and Figurine. Keep disk access off the audio thread.
pub mod bands;
pub mod characters;
pub mod drum_kits;
mod file_system;
pub use file_system::write as write_json;
pub mod mixers;
pub mod songs;
pub mod sounds;

fn sorted_names(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut names: Vec<_> = names.collect();
    names.sort_unstable();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_libraries_resolve_bundled_items_by_name() {
        let song = songs::get("hey_jude").unwrap();
        assert!(!song.tracks.is_empty());
        assert!(songs::names().unwrap().contains(&"hey_jude".into()));
        assert!(mixers::get("hey_jude").is_ok());
        assert_eq!(sounds::get("marimba").unwrap().name, "marimba");
        assert_eq!(drum_kits::get("acoustic").unwrap().name, "acoustic");
        assert_eq!(characters::get("Wren").unwrap().id, 2);
        assert!(!bands::get("default").unwrap().members.is_empty());
    }

    #[test]
    fn active_libraries_are_sorted_without_reordering_character_ids() {
        for names in [
            characters::names(),
            sounds::names(),
            drum_kits::names(),
            bands::names(),
            songs::names(),
            mixers::names(),
        ] {
            assert!(names.unwrap().is_sorted());
        }
        assert!(characters::catalog().is_sorted_by_key(|p| p.id));
        assert_eq!(characters::find(2).unwrap().name, "Wren");
    }

    #[test]
    fn library_ids_cannot_be_paths_or_include_extensions() {
        for invalid in [
            "",
            ".",
            "..",
            "../songs/hey_jude",
            "/tmp/song",
            "folder\\song",
            "hey_jude.json",
            &"x".repeat(256),
            "two\nlines",
        ] {
            let Err(message) = songs::get(invalid) else {
                panic!("Accepted {invalid:?}")
            };
            assert!(message.starts_with("Invalid file ID"), "{message}");
        }
    }
}
