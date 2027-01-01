# Recorded stems

## Try Twinkle

From the workspace root, run the following and press Play.

```sh
cargo run --release -p studio -- --song twinkle --band Starlight
```

All six parts start together on the first beat of the vocal. Sparrow and
Finch share the two music box parts. One doubles the singer two octaves up.
The other branches into lower harmony and returns to unison for the last note.
Wren plays alternating shaker strokes and fades out before the ending.
Solo both music boxes together to hear their interplay. Use **Clear mute & solo**
to bring back the full band without interrupting playback.

For a figurine session, update the software and content on every player first.
Start Nightingale as the conductor and use the usual playback controls.

```sh
cargo run --release -p figurine -- --role conductor --character Nightingale --song twinkle --dev
```

Nightingale owns the song and plays all six parts alone. As other players join,
the conductor keeps the vocal and redistributes the accompaniment. Starlight is
a Studio lineup with its own instrument settings. Physical players use their
own character settings.

## Add a vocal

1. Put a mono or stereo 16-bit PCM WAV in `data/audio/`. Use up to 64 ASCII
   letters, digits, underscores or hyphens before the lowercase `.wav` suffix.
2. In Song Editor choose **+ Vocal**, then the file. Set **First beat** to the
   timestamp in seconds where the song should begin. Use **Trim end** for an
   optional absolute stop time in the same file.
3. Set the song length and tempo. For a steady performance, a single BPM is
   enough. For flexible timing, locate a few clear phrase starts and set each
   interval's BPM to `60 × beats elapsed / seconds elapsed`. The tempo change
   belongs at the beginning of that interval. This moves the grid under the voice.
4. Add synth parts on separate tracks and save. Copy the WAV along with the
   song to each player or include both in a signed content update.

The song stores an optional object on a track with empty note events.

```json
{
  "file": "twinkle_vocal.wav",
  "beat_zero_sec": 0.31,
  "trim_end_sec": 125.3
}
```

The recording plays at its original speed. External tempo overrides require
100% for recorded songs. Editing the tempo map in Studio changes the timing of
the synth notes. The WAV follows elapsed song time through seeks, handoffs and
loop restarts. It goes silent after the trim point or file end until the loop
wraps. A shorter loop cuts the recording off.

Each player preloads only its assigned recordings before playback. Stereo is
averaged to mono, then interpolated at the output rate. The total decoded
budget per prepared player is 8,388,608 frames (16 MiB). Twinkle uses about
5.7 MiB for the vocal. No audio bytes travel in song messages.

## Recording source

[Dcoetzee, Twinkle Twinkle Little Star, sung with full lyrics](https://commons.wikimedia.org/wiki/File:Twinkle_Twinkle_Little_Star_-_sung_with_full_lyrics.ogg)
was released under [CC0](https://creativecommons.org/publicdomain/zero/1.0/).
The bundled copy is high-pass filtered at 72 Hz, peak normalized and converted
to 24 kHz mono PCM. The vocal was lightly pitch-corrected in Praat to bring
sustained notes closer to the synth tuning while preserving the original timing.
The accompaniment is an original arrangement in D-flat major for this take.
