use rust_synth_engine::song::Song;

pub(crate) fn get_song(song_id: &str) -> Result<Song, String> {
    let path = std::path::Path::new(&song_id);
    if path.file_name() == Some(path.as_os_str()) && path.extension().is_none() {
        let full_path = Song::default_path(&song_id);
        Song::read(&full_path)
    } else {
        Err(String::from("Cannot fetch song: {song_id}"))
    }
}
