# RustSynth

A Rust synth learning project with live keyboard playback and WAV rendering.

See the [figurine software checklist](docs/figurine-checklist.md) for work that can be tested before the hardware arrives.

The shared `APP_NAME` in `engine/src/config.rs` controls product naming.
Keep `slug` and `env_prefix` stable to preserve existing password paths and
environment variables. Changing `display` also changes the default hotspot
SSID, so update all band members together or set an explicit SSID.

## A recorded singer with a synth band

```sh
cargo run --release -p studio -- --song twinkle --band Starlight
```

Press Play in Band Simulator. Nightingale carries the recorded solo,
Linnet plays piano, Robin plays bass and Wren plays shaker. Sparrow and
Finch play music boxes in unison and harmony. Solo Nightingale to compare with the full mix.
See [recorded stems](docs/recorded-stems.md) for the source, timing and setup.

## Workspace layout

- `engine/` (`rust_synth_engine`) provides synthesis, note events, transport,
  the looper, mixer, JSON storage and waveform capture. Studio and Figurine
  share its character definitions, song serialization and track assignment rules. The engine uses
  Serde, serde_json, hound and fastrand and has no UI or audio-device dependencies.
- `studio/` provides the desktop UI, computer keyboard input, device streams,
  macOS Bluetooth diagnostics, and WAV output. It imports the shared engine.
- `figurine/` runs a conductor or bandmate and renders its assigned parts.
- [`updater/`](docs/figurine-updates.md) packages, verifies and activates signed releases.
- `device/` shares hardware definitions, update policy and version reports.
- `controller/` provides a Rust control library and a CLI for sending commands.
- [`protocol/`](protocol/README.md) defines the messages shared by figurines and controllers.

Figurines and Studio’s internal preview players use `Song::prepare_playback` to
build only the instruments their tracks use. They skip live keyboards and
waveform buffers. `Song::prepare_studio` keeps the full instrument bank for live
input even when playing a subset of tracks. Omit the instrument set with `None`
to use song presets. Both modes use the same audio renderer.

The figurine CLI injects a `TcpConnector` into each `Figurine`. A new transport
can implement `FigurineConnector` in [network](figurine/src/network/mod.rs)
and provide a controller using `Controller::with_connector`. The conductor
and player work with byte streams. Other languages can use the wire format
directly.

Run commands from the repository root so relative project paths continue to use
`data/songs/`:

```sh
cargo run                             # Studio (default workspace member)
cargo run -- --wav                    # Render the demo to wave.wav
cargo run -p figurine -- --help       # Show figurine commands
cargo check --workspace --all-targets
cargo test --workspace
cargo build -p figurine --release     # Builds without Studio dependencies
```

The root `Cargo.toml` owns workspace membership and release settings. Each
package declares its own dependencies; `Cargo.lock` and `target/` are shared.

## Benchmark figurine playback

Run from the workspace root on a Mac or Pi. The example renders stereo audio
offline, so it works without a speaker or a running conductor.

```sh
cargo build --release -p figurine --example playback_bench
target/release/examples/playback_bench --song hey_jude --character Linnet
target/release/examples/playback_bench --song hey_jude --character Linnet --tracks 1
```

The default workload plays all eligible tracks for 30 seconds at 44,100 Hz.
Use `--tracks 1,2`, `--rate` and `--seconds` to change it. Compare the median
of three runs with the same arguments, build profile and hardware.

On macOS and Linux, render CPU measures user and system time during synthesis.
The percentage estimates the share of one core needed for real-time playback.
Peak RSS covers the whole benchmark process, including loading the song and
presets. Neither measurement includes device callbacks or network traffic.

## Editing in Studio

Studio opens in **Character Designer**. Run either command from the repository root.

```sh
cargo run --release -p studio
cargo run --release -p studio -- --song fur_elise
```

`--song` takes the same bare song ID as the conductor. Playback starts stopped.
Studio starts with **Nightingale** on first launch. On normal exit it saves the
character name, song path, Live toggle, keyboard source and locked patch in
`.studio/preferences.json`. An explicit `--song` overrides the remembered song.
Unsaved edits are handled separately by draft recovery.
Press **▶** to hear the syllables, or use **Edit Lead**, **Edit Chords**, **Edit Bass** or
**Edit kit** to work on one part. Click **Character Designer** to return.
**Use on Player** copies the character into the selected band slot for ensemble testing.

**Save** and **Load** target the current tool. A character owns its edited
pitched sounds and references a named drum kit. Save the kit first, then
save the character. Use a new name to keep an existing shared kit intact.
Saving from Sound Designer also makes the current sound reusable on its own.

The **Song** dropdown beside **Save** and **Load** switches songs without
leaving your tab or replacing your character. It lists files in `data/songs/`.
A running preview starts the new song at its first bar. Studio asks before replacing pending song edits or a
live mixer session. Use **Edit song** → **Load** to enter another file path.
Choose **New song** → **Start blank song** in Song Editor to start with a piano track.
Use **Track** to select a part or **+ Add track** to create one.
Edit **Track name** and **Type** directly. Type sets the instrument family
and supplies the default sound role. An explicit Lead, Chords or Bass choice
is preserved when switching between pitched types.
Open **⋯** to duplicate or delete a track. **Duplicate track** makes an independent copy, including notes and drum
mappings. Older shared instruments are separated when opened in Studio.
Live mixer routing remains independent of these editing controls.

**Sound role** defaults to **Auto**, which follows the track type. Select
Lead, Chords or Bass to lock in a role from the current character.
Chords can play a single melody. **Keep overlapping notes** lets notes ring
together in any role, even on a monophonic character. Drum tracks use the kit.
Open **Band priority** and drag tracks into **Featured** in order of importance.
With two players, the conductor tries to separate the top two parts. Move a
track back to **Normal** to use family preferences. Ranking leaves mixer order
and volume unchanged.

- **Song Editor** lets you select a track, set its role and volume, edit the
  tempo map, and quantize notes. Click an empty cell to add a note, drag a
  note to move it, drag its right edge to resize it, or right-click to delete.
  Drag the bars below the roll to adjust individual note velocities, or
  select a note and edit **Velocity** from 1 to 127. Chord notes have separate
  bars. Colors run from blue through teal and gold to coral as velocity rises.
  A white outline marks the selected note. Velocity scales amplitude linearly, with
  127 preserving the original level for existing songs and keyboard recordings.
  **Follow** advances the roll and velocity lane one page at a time during
  playback. Browse manually to turn it off, then click **Follow** to resume.
  Drag a box from empty space or Shift-click notes to select a phrase.
  Move, resize, delete or duplicate the selection together. Copy notes and
  click the ruler or set **At** to choose the paste beat. The note clipboard
  stays in Studio across tracks. **Strength** controls how far quantization
  moves the selected notes toward the grid. With no selection it affects
  the whole track.
  **Time signature** groups the ruler into numbered bars. **Pickup** counts
  denominator notes before bar 1. For example, Für Elise starts with one
  eighth note of pickup in 3/8. The metronome clicks on each denominator
  note and accents bar starts. Positions and BPM still use quarter notes.
  Old songs open in 4/4. The fixed editor transport displays the song,
  current tempo, time signature, bar and zero-based beat.
  Use **From beat** and **Loop to** for a repeating preview region in
  zero-based beats. **Track** isolates a part even when muted. During
  **Track** or **▶** playback, edit notes, levels and tempo or
  undo and redo changes without stopping. Clicking a key or note plays it
  over the preview. Invalid edits leave the last valid sequence playing.
- **Sound Designer** opens on a character role. Use **+ Oscillator** to
  layer more waveforms, then adjust the shared envelope, filter, gain,
  octave and voice mode while listening. **Sound** plays a single note.
  Drag a rotary control up or right to increase its value. Hold Shift for fine
  adjustments or click its number to type. Green controls affect level, blue
  marks tuning, amber highlights dynamics and purple marks the envelope.
  Hover over an envelope slider to find its segment. Drag a graph point
  horizontally for duration or vertically for level. The graph expands short
  stages so the handles stay accessible, even for a zero-second attack.
  **Track** auditions a part matching the chosen character role. Switch to
  **Mixer synth** to audition any pitched track with a session synth.
  **Changes from** lists settings that differ from the saved preset or kit.
  Hover over a highlighted name to compare values and double-click to restore
  that setting. When the layer count differs, double-click **Layers** to
  restore the saved layer arrangement while keeping the current mix.
  **▶** respects mute and solo settings. Sound edits and
  undo/redo keep the playhead moving. Choose **Piano** for a fixed reference
  and use **Match piano**
  to adjust its measured level. Save named sounds in `data/sounds/`.
- **Drum Kit Editor** edits individual component sounds and trigger pitches.
  **Song mappings** maps notes or ranges to drum components. Set pitch
  and gain, then use **Hit** to audition a mapping. Use **+ Drum track** to
  create a kit and draw its rhythm in Song Editor. The song stores the mapping.
  **Save** stores reusable mappings and the audition kit in `data/drum_kits/`.
  Each character supplies its own drum sounds.
- **Character Designer** lets you load a character, choose its preferred family,
  edit the lead, chordal and bass sounds, and try drum kits. Audition each part
  or preview the song with this character. **Save** stores a character in the
  library. **Use on Player** applies a copy to the selected band member.
- **Band Simulator** lets you hear one to eight players. Try different
  characters and redistribute the parts. **Solo** any combination of players.
  **Mute** silences a player even when soloed. **Clear mute & solo** restores
  the whole band. These playback controls are temporary. **Edit character**
  opens a copy in Character Designer. While the band plays, edits affect only
  that player. **Solo character** lets you hear the draft alone. Choose
  **Use on Player** to keep the change in the lineup. **Save** stores the lineup with copies
  of its character settings in `data/bands/`. Loading a lineup redistributes
  the current song. Try opening `kashmir`, then load **Led Zeppelin** in
  Band Simulator and choose **▶** to hear the four-player arrangement.

Editor previews use the primary output and bypass Mixer bus routing.
**Apply to mixer** or returning to **Mixer** brings the draft into the live
session. **Discard edits** returns to the previous session. **Save** in Song Editor
writes the song to disk. Choose a new filename in `data/songs/` to keep
the original. Session synth tweaks are separate from the song.

Use Cmd on macOS or Ctrl elsewhere with **S/O** for save/load, **Z** for
undo, **Shift+Z** for redo, and **A/C/V/D** for select all, copy, paste and
duplicate. **Space** toggles preview, **Q** quantizes, **Esc** clears the
selection, and Delete or Backspace removes selected notes.

Studio keeps separate undo histories for the song, character roles, kit,
band and mixer sounds. **Song unsaved** means the file differs from the
draft. **Mixer pending** indicates changes waiting to be applied to the
live session. Studio periodically backs up editor changes under
`.studio/recovery.json` and keeps the previous version as `.bak`. On launch,
choose a recovery option or **Start fresh** to enable new backups. A recovered
song gets a separate suggested filename.

## Content library

Studio and Figurine share the engine’s [storage module](engine/src/storage/).
Use `storage::songs::get("hey_jude")` for a song ID or
`storage::characters::get("Wren")` for a character name.
Studio also uses `songs::read(path)` and `mixers::read(path)` for local files.

Run Studio and figurine from the workspace root. Each item has its own JSON file.
The active Studio tab determines what **Save** and **Load** operate on.

| Directory | Contents |
| --- | --- |
| `data/songs/` | Notes, velocities, tempo, instruments and track assignments |
| `data/mixers/` | Mixer settings and output routing |
| `data/sounds/` | One synth sound per file (`settings`) |
| `data/drum_kits/` | Component sounds, pitch overrides and reusable note mappings |
| `data/characters/` | Stable IDs, preferred families, pitched roles and drum kits |
| `data/bands/` | Lineups with a snapshot of each member’s character settings |

For sounds, kits, characters and bands, Studio derives the filename from the
name by lowercasing and replacing each non-alphanumeric character with an
underscore. For example, `Drum kit` becomes `drum_kit.json`.

Choose one sound each for Lead, Chords and Bass. All tracks with the same
role use that sound, regardless of their instrument labels. Drums use the
character’s kit and its note mappings. Preferred family guides track assignment only.

Editing a sound creates a private copy for that role. Save the character to
keep the edit. Save a sound in Sound Designer to reuse it elsewhere.
Each instrument kind also needs one default sound with an `instrument` field
for standalone mixer use.

Keep the same `data/` tree on the conductor and all bandmates. Select a character
with `--character <name>`. Keep its ID stable across devices. Restart the programs
after editing library files externally. No recompilation is required.

## Play live

```sh
cargo run
```

Focus the RustSynth Studio window, then hold keys to play notes. Multiple keys play chords.
The window captures physical key positions (the labels below assume QWERTY).

| Computer key | Note |
| --- | --- |
| A | C4 |
| W | C♯4 |
| S | D4 |
| E | D♯4 |
| D | E4 |
| F | F4 |
| T | F♯4 |
| G | G4 |
| Y | G♯4 |
| H | A4 (440 Hz) |
| U | A♯4 |
| J | B4 |
| K | C5 |
| O | C♯5 |
| L | D5 |
| P | D♯5 |
| ; | E5 |
| ' | F5 |

Releasing a key starts its release tail. Changing window focus releases live keys; loop playback continues.
Hold Shift for one octave up, or Control for one octave down. Holding both uses
the normal octave. Releasing modifiers does not change notes already sounding.
Overlapping pitches from different keys remain independently releasable.

Choose Sine, Triangle, Square, Sawtooth, White noise, Filtered noise, or Kick from the
waveform dropdown on a synth card, or press 1–7 for the selected card while playing.
Changes affect that synth and its linked tracks without restarting envelopes.

Use **Voice mode** to select Polyphonic (independent voices and chords),
Monophonic (last-note priority with a retriggered envelope), or Legato (last-note
priority while preserving phase and envelope). The mode belongs to the selected
synth. Changing it releases that synth’s live and track notes without stopping
the shared transport or other synths. Release and press live keys again to play.
Selecting the current mode has no effect.

Choose **ADSR** or **ADDSR** in the envelope panel. ADSR is the default.
Attack and the first decay each range from 0–2 seconds, Sustain from 0–1,
and Release from 0–3 seconds. In ADDSR, **Decay 1** drops from the peak to
**D1 level**, then **Decay 2** fades to Sustain over 0–10 seconds.
Switch back to ADSR to bypass the second stage without losing its settings.
Releasing a key during either decay starts the release at the current level.
**Soft attack** adds up to 100 ms to the attack for gentle strikes. The extra
time decreases linearly with velocity, reaching zero at velocity 127.
The piano uses a 2 ms attack with up to 8 ms extra on soft notes.

In the live mixer, changes apply to new notes. Existing voices and release tails keep their settings;
connected legato notes preserve the current phrase's envelope. Returning
monophonic notes use the envelope saved when their key was first pressed.
Scheduled WAV notes continue to carry their own envelopes.

The live waveform shows the most recent 25 milliseconds of the actual output,
including chords and envelope changes. It refreshes about 30 times per second and
returns to a flat line after notes finish releasing. A fixed 4× display gain makes
quiet notes easier to see; it does not change playback volume. Loud peaks can
extend beyond the display range.

All waveform displays automatically align to the cycle start of the lowest
sounding voice, including release tails. This affects only the display; chords
may still move as higher notes shift relative to the reference. With no suitable
trigger, the view uses the latest samples.

**Live** enables the computer keyboard across the Mixer and every editor tab.
Open **Keys…** to route upper and lower rows to mixer synths, layer sounds,
or change a mixer preset while playing. The keys keep working in this panel
and its dropdowns. Text fields take priority when typing. Turning Live off
releases held keys and leaves the song running.

**Mixer inputs** uses the existing keyboard routing and supports recording.
**Follow** plays the sound you’re editing. **Lock** keeps that sound as you
switch tabs or characters. Both use the primary preview output and bypass
Mixer recording. The piano shows held pitches, including octave shifts.

The transport shows tempo, time signature, bar and beat. Use **▶** and
**■** or press Space to toggle playback. Editor previews keep the current
beat across character, sound, kit and band changes. Replacing a running
preview blends the two versions for 10 ms. Switching between the Mixer
and editors during playback transfers the current beat. Finish recording or
disarm tracks before switching to an editor. Editor solos, loop regions and
band assignments apply only to preview playback.

A stereo limiter protects the primary output when you play along. **LIMIT**
appears for one second after the combined signal exceeds full scale. Lower
instrument or track levels if it lights frequently. Mixer clipping warnings
still identify overloads earlier in the signal path.

Live mode starts with sine waves in polyphonic mode. Live keys and each loop track have independent pools of eight voices, all using
their linked synth’s voice mode. Each card’s waveform and envelope controls apply
to that synth and its linked tracks, independently of which card is selected. Initial waveform
and voice mode are chosen in `studio/src/main.rs`; audio setup is in `studio/src/live.rs`.
`studio/src/ui/mod.rs` draws the window, `studio/src/keyboard.rs` tracks musical keys, and
`engine/src/synth_event.rs` defines messages sent to the audio callback. The live output layer supports floating-point and integer PCM device configurations.

## Multiple synths and track routing

The **Synth** dropdown chooses the instrument you edit and play live. **Add synth**
creates another instrument, copying the current waveform, ADSR, voice mode, and octave shift.
Use **Name** to call instruments “Noise”, “Pitches”, or anything useful.
Each synth remembers its own settings when you select another one.

Each track has a synth-assignment dropdown. Several tracks can share one synth,
or every track can use a separate synth. For example, route three drum tracks to
“Noise” and the melodic tracks to “Pitches”. Editing an instrument updates only
its linked tracks. Tracks share settings, while keeping independent voices and
note releases. Routing changes preserve the recorded notes and the shared clock;
currently sounding notes on the rerouted track release before subsequent events
use the new instrument. ADSR edits continue to apply to new notes only.

New tracks use the currently selected synth for playback and its first routed
input for recording (the first configured input if none is routed, or None if
there are no inputs). Pressing Record selects that
track’s synth for editing without changing note routing or releasing other inputs. Open **Song Editor** to
save or load a song while Mixer playback is stopped. Enter a path
such as `data/songs/my-song.json` in **File path**. The default folder
is `data/songs`, created automatically when saving (relative paths use the directory
where you started the app). Saving keeps the previous file as a `.bak` backup before replacing it; loading replaces the current
session, so save your current work first.

Projects use versioned JSON and include recorded notes, named instruments,
track routing, mute/volume, BPM, beats, and click settings. Event times are stored as fractional beats without quantization, so tempo and
audio device sample-rate changes preserve their musical timing. Loading leaves
playback stopped; press Play to hear the recording. Files are validated before
replacing the session. File I/O runs outside the audio callback. These are editable
recordings, rather than audio exports; `--wav` still renders the built-in demo.

## Figurine characters

Each character has its own pitched sounds, voice modes, drum kit, and preferred
instrument family. Set the character in the device file or with `--character`.
Multiple copies of a character can join, and they keep distinct
labels such as **Wren** and **Wren 2** while connected.

### Automatic startup on Linux

Follow the [systemd setup guide](docs/figurine-service.md) to start a
provisioned figurine at boot, manage it without a terminal and inspect logs.

### Figurine versions and updates

Run `cargo run -p controller -- --address 127.0.0.1:9000 version --all` to
inspect the whole band. Omit `--all` for the network host. See the
[update guide](docs/figurine-updates.md) for private releases, offline peer
sharing, recovery and a two-device laptop test.

### Device configuration

Try the [Mac](figurine/examples/config/mac.json),
[Pi with peripherals](figurine/examples/config/pi.json) or
[headless](figurine/examples/config/headless.json) example from the repository root.
To start on loopback with keyboard controls, run

```sh
cargo run -p figurine -- --config figurine/examples/config/mac.json --role conductor
```

To set a local default, copy the desired example to `.figurine/device.json`.
These commands keep an existing file intact.

```sh
mkdir -p .figurine
cp -n figurine/examples/config/mac.json .figurine/device.json
cargo run -p figurine
```

The application only reads this file. A supplied file must include a registered
`character`. Optional `input` accepts `remote` (default), `terminal` or `button`.
Managed installs require a `hardware` ID from [hardware](hardware/) or `development` for laptop tests.
Optional `status` accepts `off` (default), `terminal` or `neopixel`. Omit the
file entirely to keep using `--character`. An explicit `--config` must exist.
Invalid files and unknown fields fail at startup.

Mutable preferences live in `.figurine/preferences.json`, independent of the
device file. A [sample preferences file](figurine/examples/config/preferences.json)
uses reduced volume for bench testing. Copy it to a writable location before
using it. All top-level fields are optional. If you supply `volume`, include
all three integer percentages from 0 to 100.

```json
{
  "network": "existing",
  "updates": { "security": true, "software": true, "content": true },
  "volume": { "master": 20, "limit": 40, "player": 100 }
}
```

- Explicit CLI settings take priority over saved settings, then built-in
  defaults. For example, `--character Wren --dev` temporarily chooses Wren and
  terminal input. Use either `--dev` or `--input`.
- Network defaults to `existing`. A saved `hotspot` preference requires Linux
  and an explicit `--role conductor` or `--role bandmate`. Override it for one
  run with `--network existing`. Keep [Wi-Fi credentials](docs/figurine-wifi.md)
  separate. Network changes take effect on restart.
- Role, address, song, scheduling, unrestricted playback, logging and recovery
  options remain launch arguments. Paths are relative to the working directory.
- Give concurrent instances separate `--preferences` paths. The same preferences
  path retains its volume when you swap characters or change `--config`.
  A missing preferences file uses defaults until volume changes.

### Automatic bands

On a trusted existing LAN, run this on each Pi, changing the character as desired.

```sh
cargo run --release -p figurine -- --character Robin --input button --status neopixel
```

The default `--role auto` searches for one band over loopback and IPv4 broadcast on UDP 9000.
If none answers, the device listens on TCP 9000 on all interfaces. Anyone on
the network can issue commands. Keep the same song library on every device.
Keep the same character files on every device too.

### Song ownership

By default the musical conductor can select only its own songs. Each
`data/characters/*.json` profile contains an ordered `songs` array of bare
song IDs. Its first entry is the default. Use `--song` to start on another
owned song. The controller's song list, direct changes, button skips and
simulator picker follow this same repertoire.

| Character | Songs in playback order |
| --- | --- |
| Robin | `hey_jude` |
| Wren | `dammit` |
| Linnet | `fur_elise`, `bwv_847` |
| Thrush | `night_drive` |
| Nightingale | `ode_to_joy` |
| Sparrow | `dreidel` |
| Finch | `frere_jacques` |
| Lark | `paper_lanterns` |
| Starling | `kashmir` |
| Oriole | `clockwork_march` |

Every bandmate can play any part with its own lead, chordal, bass and drum
sounds. The conducting player always gets the highest-priority playable
lead, with ties decided by song order. Songs without a lead use normal
family allocation. Ownership follows the character, so duplicate figurines have the
same songs. A song can belong to at most one character. To move it, edit
both profiles and restart the figurines. A character without songs can join
a band but cannot conduct in ownership mode. Studio can edit the whole
library. Saving a new character copy leaves its song list empty.

When the conductor changes, the band cancels queued changes, stops at the
earliest synchronized handoff and selects the incoming conductor's first
song. Press Play to restart. The network host stays put during a manual
transfer. If the host disappears, automatic players rediscover each other
and the new host takes the lead.

For the full library use `--unrestricted` on the simulator or figurine that
starts the band. Set it on all automatic devices if any of them might start
a new band. In this mode the startup default is `clockwork_march`, manual
leadership transfers keep playing, and recovery retains the confirmed song
and tempo with playback stopped. A joining player follows the host's mode.
These are playback rules for a trusted network.

Use the new host’s address for remote commands after recovery.
An explicit `end-session` ends the group without restarting discovery.

### Explicit roles

For a fixed address, a network that blocks broadcast, or a managed hotspot,
choose roles explicitly. These roles do not rediscover a lost network host.
Explicit conductors can optionally set `--song`. Bandmates omit it and can choose their own join and exit timing with `--schedule`.
From the repository root, pass a song ID such as `hey_jude` or `dammit` to
`--song`. The figurine looks in `data/songs` and appends `.json`.

Start the conductor in one terminal. It waits for a `play` command and can run without a terminal attached.

```sh
cargo run -p figurine -- --role conductor --song hey_jude --character Robin
```

Start playback from a second terminal on the same machine.

```sh
cargo run -p controller -- play
```

For a standalone band, see [Figurine Wi-Fi on Raspberry Pi OS](docs/figurine-wifi.md).
With `--network hotspot`, the conductor hosts Wi-Fi and bandmates join it.
Set up credentials first. Switching Wi-Fi can disconnect SSH.
The default `--network existing` leaves your connections unchanged.

For a Pi on your LAN, add `--address 0.0.0.0:9000` to the conductor command
on the Pi. From your laptop, use the Pi's LAN address, for example
`cargo run -p controller -- --address 192.168.1.86:9000 play`.

### Manage a session

Update the conductor and every player together. The new player handshake
uses version 0x10 to carry the individual volume. Only expose the listener on a
trusted network. Anyone who can reach it can issue these commands.

```sh
cargo run -p controller -- status
cargo run -p controller -- transfer-leadership --id 2
cargo run -p controller -- remove-player --id 2
cargo run -p controller -- end-session
```

Use `status` to find the current player ID, including for duplicate characters.
It shows the song, playback state, tempo, network, and connected players.
During a handoff it labels the target state. IDs can be reused after departure.
Player 1 runs on the network host and cannot be removed. Transfer leadership to any connected ID, including 1. A removal request uses
the bandmate’s exit schedule and redistributes its parts. Run `status` again
to confirm departure.

`stop` rewinds and keeps the band together. `end-session` immediately ends
the figurine processes and requests network cleanup. It leaves the Pis
powered on. See the [hotspot instructions](docs/figurine-wifi.md) for remote
commands and recovery timeouts.

### Adjust the band volume

```sh
cargo run -p controller -- status
cargo run -p controller -- volume --percent 80
cargo run -p controller -- volume-limit --percent 60
cargo run -p controller -- volume --id 2 --percent 50
```

Use the player IDs from `status`. In this example the band plays at 60%,
and player 2 plays at 30%. Raising the limit restores the requested master
level up to the new limit. All three controls default to 100%. Zero mutes
without pausing. Changes during playback fade over 10 ms. These percentages
scale digital samples and don't specify speaker loudness in decibels.

The simulator has Master and Limit sliders above the cards and a Volume
slider per connected figurine. Release a slider to apply it. The physical
button gestures are unchanged.

Each figurine stores its own level and the last band's master and limit in
[preferences](#device-configuration). With default paths, if preferences
are absent, startup copies the previous `.figurine/volume.json` into the
new format and keeps the original. A custom `--preferences` path starts
independently. The legacy `--volume-file` option still reads and writes a
standalone volume file and bypasses migration.

Joining adopts the host's master and limit
while retaining the device's individual level. A replacement host starts
with its last received settings. The simulator remembers each slot and
character under `.figurine/simulator-<port>/`. Use `--port 0` for a temporary
session without disk storage.

### Check a figurine on the bench

Build both executables with `cargo build --release -p figurine --bins`.
Stop the local player before using the same audio, GPIO or SPI devices.
The check program runs without a character or song library.

```sh
target/release/figurine-check --test output
target/release/figurine-check --test speaker
target/release/figurine-check --test button
target/release/figurine-check --test ring
target/release/figurine-check --test network --address 127.0.0.1:9000
```

- **Output** checks the default audio format without playing anything.
- **Speaker** sends a one-second 440 Hz tone with short fades, at 4% digital
  peak scaled by saved volume. Pass the same `--preferences` or `--volume-file`
  options as the player. Listen for distortion or silence. A successful stream alone cannot
  verify the speaker.
- **Button** prints GPIO edges, press count and recognized gestures without
  executing commands. Use Ctrl-C to finish. No detected presses means failure.
- **Ring** walks a single pixel around the ring in red, green and blue with
  the normal brightness cap. Check direction and color order by eye.
  Button and ring checks require Linux and the configured Pi peripherals.
- **Network** requests status from an already running conductor. Substitute
  the host's LAN address when checking from another computer.

For a longer run, add `--diagnostics-log` to the regular player command.
Choose a new filename for each run. Existing files are never overwritten.

```sh
target/release/figurine --character Robin --input button --status neopixel \
  --diagnostics-log robin-bench.csv
```

The CSV records elapsed seconds, connection, playback, leadership, interval
peak level, cumulative button presses and cumulative stream errors approximately
once per second. Stream errors include more than underruns. Linux adds
cumulative process CPU seconds, resident memory in KiB, thermal zone 0 in °C
and raw `vcgencmd get_throttled` flags when available. Empty fields mean
unavailable. The external power sensors still use the separate bench logger.
Diagnostics are off by default.

### Browse the conductor library

To browse the running conductor’s library from your laptop, use one of these commands.
The conductor can be stopped, paused or playing as long as its process is running.

```sh
cargo run -p controller -- --address 192.168.1.86:9000 list songs
cargo run -p controller -- --address 192.168.1.86:9000 list characters
```

Other categories are `sounds`, `drum-kits`, `bands` and `mixers`. Without
`--address`, the controller queries a running conductor on `127.0.0.1:9000`.
Song names are IDs you can pass directly to `change-song --song`. Character, sound and drum kit
names reflect the conductor’s active catalogs. Restart it after editing those
files externally. Song, mixer and band listings are read from disk on request.

Ctrl+C or SIGTERM exits the local process. Use `end-session` to stop all automatic players.
The conductor defaults to `--log-level info`. Add `--log-level debug` to see
each loop restart. Audio stream errors appear at `warn`.

Join from another terminal:

```sh
cargo run -p figurine -- --role bandmate --character Wren
```

Add `--address HOST:PORT` to the bandmate command to connect to a conductor on
another machine.

Choose one local input for either role. Remote commands work in every mode.
`--input remote` is the default. `--input terminal` is equivalent to `--dev`.

On a Raspberry Pi 4 running recent Raspberry Pi OS, use `--input button` for
a single momentary switch. With power disconnected, wire BCM GPIO17
(physical pin 11) through 10 kΩ to 3.3 V (pin 1), and through a normally
open momentary switch to ground (pin 6). Never connect GPIO17 to 5 V.

```sh
cargo run --release -p figurine -- --role conductor --song hey_jude --character Robin --input button --address 0.0.0.0:9000
```

On a trusted LAN, bandmates can also use `--input button` with the conductor's
address. The account needs access to line 17 on `/dev/gpiochip0` with Linux
GPIO v2 debounce support. Wait for the ready log. Linux filters contact bounce for
25 ms. The input worker discards events older than 500 ms. Use Ctrl+C or
SIGTERM to exit.

GPIO switches and simulator buttons share one Rust gesture handler.

| Gesture | Action |
| --- | --- |
| Single tap | Play or pause after the 300 ms follow-up window |
| Double tap | Next song |
| Triple tap | Previous song |
| Tap, then hold the second press for 2 s | Take the lead without changing the music |
| Hold for 3 s | Shut down this figurine |
| Release during a mint or amber countdown | Cancel the hold |

Each press flashes the full ring white once. Releasing the
button and confirming playback produce no additional flash.
Double and triple taps go straight into a sweep from twelve o’clock, clockwise
for the next song and counterclockwise for the previous song.
During playback the old song continues until the sweep ends, when all
players start the new song together at beat zero.
Holding the button produces quick white pulses until the amber ring starts
filling at 0.8 seconds. It fades to black at shutdown. Start a second press
within 300 ms of a tap to fill mint instead. A successful transfer sweeps mint
and turns the whole ring mint. It dims when paused and pulses during playback.
Stop and rewind is available from the controller and simulator toolbar.
On the Pi the gesture exits the figurine process. The board stays powered.
Restart the program manually until a hardware power controller is available.

**Headless endurance test**

Run a full 30-minute playback trial or a short smoke test from the workspace root.

```sh
cargo run --release --locked -p simulator -- endurance > endurance.jsonl
cargo run --release --locked -p simulator -- endurance --seconds 5 --unrestricted
```

The simulator runs on loopback with software audio and temporary settings.
[Read the scenario and report guide](docs/figurine-endurance.md) for details.

**Band simulator**

From the workspace root, start with a single Robin or add players at launch.

```sh
cargo run --release -p simulator
cargo run --release -p simulator -- --character Linnet --bandmate Wren --bandmate Thrush
cargo run --release -p simulator -- --unrestricted --song clockwork_march
```

Open [the simulator](http://127.0.0.1:8787/). Use `--port` to override 8787
or `--port 0` to pick an available port for a second instance.
Use `--character` to choose the first figurine or `--silent` to render without speakers. Ctrl+C ends the session. Closing a tab leaves it running.

- Add up to seven bandmates, including duplicate characters. New cards
  start off. Tap the bird to power on and join, or to rejoin after disconnecting.
  The entire wake gesture leaves playback alone. Subsequent presses use the gestures
  above. Space and Enter work too. Players supplied with `--bandmate` start on.
  The song picker switches at the earliest synchronized handoff. Button skips
  switch at the end of the sweep.
- Watch the assigned parts, activity, beat, ring and audio meter. **Disconnect**
  keeps the player out until it rejoins. **Network loss** cuts the player connection
  and exercises automatic recovery. Test either on the network host to trigger a new election.
- Choose **Test** on a card to mute its output with a stream fault, change
  its battery level, force power loss, or remove a bandmate. At 10%, the right half
  of the ring turns yellow. The meter drains from top to bottom, turning red by
  5% and shrinking to one red LED at 1%. The left half shows playback until shutdown at 0%.
  **Charging** connects a simulated charger to the selected figurine. The battery
  gains 1% per second even while powered off. A pulsing green arc fills clockwise
  from twelve o’clock. The entire ring turns solid green at 100%.
  **Drain** is off by default. Enable it per figurine to use 1% per second of
  playback, including musical rests. With both switches on, playback holds the
  charge steady and pausing resumes charging.
  Under **Simulate faults**, **Reset all faults** restores network and audio
  across the band. Battery level, charging and power stay unchanged.

**Playing with physical figurines**

The default `--network isolated` gives each simulator a private loopback band.
Use `--network existing` to play with other simulators and physical figurines
on the same trusted LAN. Start them in any order. The browser stays on localhost.

```sh
# Laptop
cargo run --release -p simulator -- --network existing --character Robin

# Pi with a wired button and LED ring
cargo run --release -p figurine -- --character Wren --input button --status neopixel
```

For a Pi without hardware, use `--character Wren` alone. To try a second
simulator on the same laptop, give it a different browser port with `--port 8788`
and the same `--network existing` option.

- Leave the Pis in their default automatic role. Everyone uses the same
  [discovery and recovery](#automatic-bands) over UDP and TCP port 9000.
  Devices must be able to exchange IPv4 broadcasts. Anyone who can reach
  the band port can issue commands. Keep the song library in sync.
- Tap once, then hold the second press for two seconds on a physical or
  virtual button to take the lead. Playback continues during a manual transfer only with `--unrestricted`.
  If the conductor or host disappears, the surviving band stops and
  elects a replacement. Tap to play again.
- The toolbar controls the whole band through a connected virtual player.
  The song picker follows the conductor’s repertoire. Cards, test controls and the
  count cover simulated devices only. Physical players share the band limit.

Both modes run the production figurine runtime. The simulator supplies the
buttons, rings, battery readings, audio output and fault controls. It cannot
measure power, wireless range, GPIO bounce or physical LED brightness.

**Local status feedback** works with either role and any input mode.

| Ring | Meaning |
| --- | --- |
| Blue sweep | Connecting or reconnecting |
| Steady mint or dim blue | Conductor or bandmate ready |
| Pulsing mint or blue | Conductor or bandmate playing. The beat stays visible through rests and local audio makes the ring brighter. |
| Dim mint or very dim blue | Conductor or bandmate paused |
| Red pulse | Audio stream error within the last second |

`--status terminal` logs state changes at info level. The default
`--status off` skips the reporting thread and audio level scan.

On Linux, `--status neopixel` uses the same animation on a 24-pixel RGB
ring. Complete the bench wiring and single-pixel check first. Reserve
SPI0 for the ring, enable access to `/dev/spidev0.0` and use GPIO10
(MOSI) through the level shifter. The driver requests 2.4 MHz and caps
each channel at 25/255. Normal shutdown clears the ring.

The conductor checks heartbeats and playback confirmations on successive loop
iterations. Clock sync, playback commands and song preparation still run in
sequence with deadlines in [figurine settings](figurine/src/config/mod.rs). If clock sync
loses a player, the band redistributes its parts before scheduling playback.

Both figurine roles run headless by default. Ctrl+C or SIGTERM on a bandmate
leaves the session. To simulate device buttons on macOS or Linux, append
`--dev` to either command in a terminal.

```sh
cargo run -p figurine -- --role conductor --song hey_jude --character Robin --dev
cargo run -p figurine -- --role bandmate --character Wren --dev
```

| Key | Effect | Controller subcommand |
| --- | --- | --- |
| Space | Play or pause | `toggle` |
| S | Stop and rewind | `stop` |
| N | Next song | `next-song` |
| P | Previous song | `previous-song` |
| Q | Exit this device's session | Local only |

Playback keys on either device use the same TCP controller as the CLI.
The conductor cycles through its ordered songs, wrapping at either end.
In unrestricted mode the order is alphabetical. The N and P keys use the same timing as
next and previous on the physical button.

A song track can specify `"role": "lead"`, `"chordal"`, `"bass"`, or
`"percussion"` alongside its instrument ID. Older files infer the role from
the instrument. A chordal track can contain single notes, arpeggios, or chords.
Percussion tracks select their kit component through their instrument kind
(kick, snare, hi-hat, or tom).

A grouped drum kit is one instrument and one assignable track. In the song
JSON, add a `drum_map` to a percussion instrument. Each entry has an inclusive
`first` and `last` MIDI note, a percussion `kind`, an optional fixed `play_pitch`,
and a `gain` from 0 to 1 (default 1). Live kit tracks ignore unmapped keys
during recording. Loading or saving a song with an unmapped drum note reports
the offending track, pitch, beat and kit. The player's kit supplies the
component sound. Omit `play_pitch` for hi-hats so the Toy and Soft kits
can center the noise near 7.9 kHz. An explicit pitch overrides the preset.
The March kit maps 36 to kick, 38 to snare, 42 to hi-hat and 55–62 to toms.
Studio shows the map on the instrument card.

Pitched character presets have a fixed gain adjustment for each sound.
The engine uses Linnet's piano as the level reference so changing players
keeps the mix closer to the song's intended balance. These adjustments
leave the saved track faders and drum kits unchanged.

Linnet plays polyphonically in every pitched role. Other characters use
polyphonic chordal voices, monophonic bass and monophonic or legato leads.
Set `"requires_polyphony": true` on a track whose notes must sound together.
It keeps the chosen role and timbre while allowing simultaneous notes.
The default is false, so ordinary legato phrases still use the character's mode.

Update the conductor and bandmates
together so they use the same character catalog. The handshake sends the
character ID, and each device looks up the character’s defaults locally.

| Character | Lead | Chordal | Bass | Drum kit | Preferred family |
| --- | --- | --- | --- | --- | --- |
| Robin | `Strings lead` | `Strings` | `Mellow bass` | `room` | `strings` |
| Wren | `Marimba` | `Marimba` | `Mellow bass` | `mallet` | `percussion` |
| Finch | `Chiptune lead` | `Chiptune` | `Chiptune bass` | `chiptune` | `synths` |
| Lark | `Strings lead` | `Mellow` | `Strings bass` | `room` | `voices` |
| Sparrow | `Music box lead` | `Music box` | `Marimba bass` | `toy` | `keys` |
| Starling | `Reed organ` | `Reed organ` | `Reed organ bass` | `tight` | `keys` |
| Oriole | `Mellow lead` | `Strings` | `Mellow bass` | `soft` | `voices` |
| Thrush | `Mellow lead` | `Strings` | `Mellow bass` | `soft` | `strings` |
| Linnet | `Acoustic piano` | `Acoustic piano` | `Acoustic piano (custom)` | `acoustic` | `keys` |
| Nightingale | `Choir lead` | `Choir chords` | `Choir bass` | `soft` | `voices` |

### Play Für Elise

The `fur_elise` project is a looping arrangement of Beethoven’s opening theme
for six piano parts. Melody I and Melody II trade phrases and switch roles on
the reprise. Harmony plays below Melody I in the middle and above it in the
final answer. Both melodies use volume 0.81 and Harmony uses 0.55.

One Linnet plays everything. With two, Melody II shares a player with Harmony
because they play at different times. With three or more, each of these parts
gets a separate player. Six Linnets can each take one part.

```sh
cargo run --release -p figurine -- --role conductor --song fur_elise --character Linnet --dev
```

Press Space to play. Run the following command in each additional terminal
to add another pianist on the same computer.

```sh
cargo run --release -p figurine -- --role bandmate --character Linnet
```

In Studio, load `data/songs/fur_elise.json` or select
**Acoustic piano** under **Instrument** to play it yourself. The piano uses
12 sine layers and a brief hammer strike from filtered noise. In Sound Designer,
solo oscillators 1, 2 and 3 together to hear the three unison strings.
The second is 0.72 Hz sharp and the third is 0.43 Hz flat.
Solo oscillator 13 to hear the hammer strike on its own.

### Play Bach’s Prelude No. 2 in C minor

The `bwv_847` project covers all 38 measures of the prelude from Book I of
*The Well-Tempered Clavier*. Five Linnets share the treble accents, upper
motion, inner voices, lower motion and bass line. The arrangement uses
[Davide Castellone’s public-domain Mutopia edition](https://www.mutopiaproject.org/cgibin/piece-info.cgi?id=550).

```sh
cargo run --release -p figurine -- --role conductor --song bwv_847 --character Linnet --dev
```

Press Space to play. The loop lasts 80.25 seconds at 100%. It starts at
120 BPM, moves to 160 at beat 108 (Presto), 40 at beat 132 (Adagio), and
96 at beat 136 (Allegro). Beat positions count from zero.

### Changing tempo

From another terminal, slow the whole band to 80% or restore the score.

```sh
cargo run -p controller -- tempo --percent 80
cargo run -p controller -- tempo --percent 100
```

The conductor accepts whole percentages from 25 to 200. It schedules a
shared change during playback and preserves the current beat when paused.
The percentage stays in effect across song changes until you change it
again or restart the session. It never edits the song file.

In song JSON, `settings.bpm` is the opening tempo. The optional top-level
`tempo_changes` array holds up to 32 changes in strictly increasing beat
order. Each entry sets an absolute BPM until the next change or loop end.
For example, `{"position_beats": 8.5, "bpm": 90}` sets the tempo to 90 BPM
at beat 8.5. At 80% the band plays that section at 72 BPM. Studio preserves
these changes when saving. Its initial BPM control edits the opening tempo.

### Changing songs during a session

From another terminal, send the project name to the running conductor:

```sh
cargo run -p controller -- change-song --song hey_jude
```

The command defaults to `127.0.0.1:9000`. For another address or port, put `--address 192.168.1.8:9500` before the subcommand.

The conductor loads the song from its own `data/songs` directory and sends it
to the players. The command exits when the conductor accepts the request.
An invalid song returns an error and the current song continues. While paused
or stopped, selecting a song prepares it at beat zero for the next play command.

### Scheduling commands

Use `--schedule` after a controller command to choose when it takes effect.
The song example requires Wren as conductor or an unrestricted band.

```sh
cargo run -p controller -- change-song --song dammit --schedule next-beat
cargo run -p controller -- tempo --percent 80 --schedule next-note
cargo run -p controller -- pause --schedule loop-boundary
cargo run -p figurine -- --role bandmate --character Wren --schedule next-beat
```

| Commands | Default timing |
| --- | --- |
| `change-song`, `next-song`, `previous-song` | `immediate` |
| `play`, `pause`, `stop`, `toggle`, `tempo` | `immediate` |
| Player joins and leaves | `next-note` |

`immediate` means the earliest synchronized time after preparation with a
minimum 500 ms lead. Next and previous reserve 600 ms from acceptance for
the sweep, including when sent from the CLI. Preparation overlaps that window.
Selecting a song by name skips that extra wait.

The other options wait for the first note onset (`next-note`),
whole beat (`next-beat`) or loop restart (`loop-boundary`) at or after that
time. Song changes use the outgoing song's clock and start the new song at
beat zero. While playback is held, the clock is stationary, so play resumes
from the held beat as soon as the players are ready and synchronized.

Each bandmate chooses its own timing for joining and leaving. Q in dev mode,
Ctrl+C or SIGTERM requests a departure on the next clock check. The player
keeps playing until the handoff. A second Ctrl+C forces a disconnect.
Unexpected disconnects use `next-note` for redistribution. Planned changes
wait for any scheduled handoff to finish. While paused or stopped, the
conductor updates membership without waiting for a beat.

Rebuild conductors and bandmates together for the new player handshake.

You can also send transport commands from another terminal. Use the conductor's
LAN address in place of `127.0.0.1` when it runs on another device.

```sh
cargo run -p controller -- --address 127.0.0.1:9000 pause
cargo run -p controller -- --address 127.0.0.1:9000 play
cargo run -p controller -- --address 127.0.0.1:9000 stop
```

Pause keeps the current beat for the next play command. Stop returns to beat
zero and keeps the session open. Wait for the conductor's playback confirmation
before sending another transport command. Update all bandmates to the same build
so they understand scheduled pauses and stops.


### Assigning instrument families

Choose Wren to prefer percussion, or see the table above for each character's
preferred family. For example, start a conductor with `dammit` and join as Wren
to take the grouped drum kit when it is available.

On each join or leave, the conductor starts with character preferences.
It distributes whole families first, then splits them by instrument type
when there are enough players. For example, two percussion players can
take Drumset and Electronic separately. The hierarchy supports eight levels
including the family.

A song can give a track an `assignment_priority` from 0 to 255. It defaults
to 0 and affects placement independently of volume. Within an instrument
type, the conductor deals higher priorities first, shuffling ties. After
family assignment it separates the highest-ranked positive priorities
across players, trading supporting parts where possible. For example,
two players can trade calls and answers even if both leads are synths.
Give featured parts distinct priorities to specify the order.

| Song | Parts before doubling | First parts to separate |
| --- | ---: | --- |
| `bwv_847` | 5 | Treble accents, bass line, lower motion |
| `clockwork_march` | 8 | March call, answer, countermelody |
| `dammit` | 8 | Riff guitar, lead, bass |
| `dreidel` | 5 | Melody, lower harmony, plucked octave |
| `frere_jacques` | 4 | Four canon voices in entry order |
| `fur_elise` | 6 | Melody II, Melody I, harmony |
| `hey_jude` | 7 | Lead, lower harmony, upper harmony |
| `kashmir` | 5 | Rising guitar, room kit, pedal bass, wordless call |
| `night_drive` | 8 | Lead call, answer, synth bass |
| `ode_to_joy` | 6 | Ode call, answer, bass |
| `paper_lanterns` | 8 | Lantern call, answer, soft harmony |

Every player gets a track. Spare players take other parts first. When players outnumber tracks, each extra player doubles a part from their preferred family if available, or from the whole song otherwise. The conductor picks the least duplicated eligible part and breaks ties randomly. Hosting requires a song with at least one track.

## Synth presets

Choose the instrument from **Instrument** on the synth card. Song Editor lets you override the inferred role for each pitched track. **Preset** lets you audition another sound during the session. Loading the song restores each instrument’s default sound.

| Preset | Sound |
| --- | --- |
| Sine keys | Clean sustained sine tone |
| Acoustic piano | Struck strings with a bright attack and a fading, slightly detuned resonance |
| Pluck | Short triangle pluck with a velocity-sensitive attack |
| Soft pad | Slowly swelling detuned layers with a long release |
| Bass | Monophonic sawtooth for bass lines |
| Lead | Square-wave legato lead |
| Kick | Low sine hit with a fast downward pitch sweep |
| Hi-hat | Very short white-noise hit |
| Snare | Longer white-noise burst |
| Noise tom | Percussive filtered noise that follows the played key |
| Guitar | Pick transient, fading upper harmonics and a resonant body |
| Lead voice | Clear sustained triangle melody |
| Harmony voice | Softer supporting triangle tone |
| Ooh voice | Rounded backing voice with a gradual onset |

The character sound library also includes these families of layered sounds.

- **Marimba** emphasizes the strike with quick upper partials and a longer wooden tone.
- **Music box** pairs a detuned fundamental with short metallic overtones.
- **Strings** blends slightly detuned layers. The bass keeps a centered low end.
- **Reed organ** adds sustained octave and upper-register tones.
- **Mellow** keeps the fundamental prominent and adds brightness on stronger strikes.

Presets update that card’s waveform, ADSR, voice mode, and octave shift in one audio
command. Linked tracks share the change, while other synths and the transport
continue untouched. Synth names, track assignments, and recorded notes are kept.
A changed voice mode releases that synth’s notes; waveform changes affect held
voices and ADSR changes apply to new notes. Manual edits show **Custom** unless the settings match a preset.
To create a separate preset instrument, click Add synth first, then choose its
preset and name it. The default sounds are defined in `data/sounds/`.

The **Octave shift** setting is independent for each synth, from −3 to +3 octaves.
All built-in sounds and drum kits default to 0, so the song sets the register.
Save a custom patch on a character to deliberately transpose a role. Keyboard Shift and
Control add +1 and −1 on top of this setting. Changes affect new live notes and
new playback events, leaving held notes at their original frequency. Loops store
the played pitch before the synth's shift, so it is applied exactly once; routing
a track to another synth uses that synth's octave. Resulting pitches are limited
to the MIDI note range 0–127. Plain white noise ignores pitch; filtered noise's
band-pass follows the shifted frequency.

## Layering oscillators

Each voice can mix up to 16 independent oscillators. In Sound Designer,
Drum Kit Editor or a mixer synth card, **+ Oscillator** copies the last waveform
at 40% level, octave 0 and +7 cents. Try two sawtooths for a slow beating
sound or a quieter sine one octave below a triangle for a fuller bass.

**Amplitude**

- **Level** sets each oscillator’s amplitude from 0 to 100%. If the sum
  exceeds 100%, all levels scale down proportionally. Use 0% to mute
  a layer while keeping its settings.
- **Key tracking** adjusts a layer’s level by up to ±6 dB per octave from
  middle C (C4). It follows the note after patch transposition, before
  individual oscillator tuning. Zero keeps the same balance across keys.

**Dynamics**

- **Velocity** adds sensitivity to key velocity. At 0%, only the overall note
  volume responds. At 100%, half velocity also halves this layer’s contribution.
  Full velocity always gives the original tone.
- **Damping** fades one layer. At a setting of 1 its amplitude falls to a
  quarter after one second. Zero leaves the layer unchanged.

**Tuning**

- **Harmonic** multiplies the tuned frequency by a number from 1 to 32.
- **Octave** shifts a layer by up to three octaves relative to the patch.
- **Detune** adjusts tuning by up to 100 cents either way (one semitone).
- **Offset** adds a fixed offset of up to ±100 Hz afterward.

**Harmonic stretch** models string stiffness across the keyboard. Set the
stiffness coefficient in parts per million at C2, C4 and C6. Values blend
smoothly by octave and hold steady beyond the end keys. Higher values sharpen
layers with higher **Harmonic** numbers more. The fundamental, kick and noise
layers stay unchanged. **Offset** still applies last. Set all three values to
zero to disable stretch, the default for older sounds.

**String count** lets the bass play fewer unison strings. It uses the first
pitched ×1 layer and the next two ×1 layers in that octave. Set the keys where
the second and third strings reach full level. Each fades in over the preceding
four semitones, transferring level from the first string. The piano uses C2 and
C3. Turn the option off to play all layers at their usual levels on every key.

White noise ignores tuning. Filtered noise uses it for the center frequency.

Each oscillator has its own card. The number, waveform selector, accent stripe and
trace share the waveform’s color. Controls line up across cards and wrap on
narrow screens. Each scope shows the live contribution of one oscillator across active
voices, before the synth filter. **Scope auto zoom** magnifies quiet layers
without changing the audio. Turn it off to compare layers on a shared scale.
Traces align independently at rising zero crossings. Mixer cards show their keyboard and
linked tracks. Designer previews combine voices using the displayed oscillator
settings. Click **Oscillators** to collapse the list and pause capture.

**Compact** shows the waveform, live scope and level on each card. Click the
numbered arrow to expand or collapse any one card. Switching Compact on or
off resets all cards to that view. These choices stay in Studio.

In Sound Designer, **S** highlights soloed layers in gold. **M** mutes a
layer. Muted layers and those excluded by a solo dim but remain editable. Solo several
layers together or use **Clear S/M** to hear the full mix again. These
buttons only affect previews. Saving keeps the complete patch.
In **▶**, sound edits and oscillator solo/mute follow every
instance of the instrument kind, even across roles. For example, changing
Linnet’s bass in Für Elise lets you hear the edit on all six piano parts.
Only the selected role or mixer synth is edited in the draft.
Try the **Velocity** slider under **Level & audition** at 40 and 127,
then press **Sound** at each setting to compare the tone.

All oscillators share the note envelope, voice mode and synth filter.

In **Vocal articulation**, choose **+ Add formants** if needed. The four
vowel buttons change only the five resonance bands. They preserve the
oscillators, pitch, octave, envelope, mix and consonant. **Custom** opens
the band editor. The syllable label follows the bands stored in the sound.

Choose **Phrase** to sing up to 64 syllables. Select a numbered step to
edit its vowel, consonant and transition. **+ Add** appends an open Ah.
**Duplicate** inserts a copy after the selected step. The arrows move it.
**▶ Step** auditions the selection and **▶ Phrase** plays one cycle at the
audition pitch and duration. **Single** keeps only the selected syllable.
All steps share the mix and one set of custom bands.

- **Sequential** reads left to right. **Ping-pong** reverses at each end.
- **Shuffle** uses each step once per pass. **Random** allows repeats.
- Each track advances on distinct note starts. A chord takes one step,
  and overlapping notes keep their own vowels through release. The pattern
  restarts with the song loop. Seeking or changing players restores the
  same step, including shuffle and random choices.

Nightingale uses **Choir lead**, **Choir chords** and **Choir bass**.
Hover over a phrase in the preset picker to see its syllables and order.
**Choir echoes** moves back and forth between Hoh, La, Nee and Moo.
**Choir scat** shuffles six short syllables. For a single sound, try
**Syllable Da**, **Syllable La** or **Syllable Tee**.
Try **Edit Lead**
and **▶** with `cargo run --release -p studio -- --song fur_elise`.
Save the character to keep a role's phrase tied to its preset. Saving a
sound includes the phrase in the sound itself. Phrases are optional and
songs need no pronunciation data.

Try **Vowel Ah**, **Vowel Ee**, **Vowel Oh** or **Vowel Oo** in Sound Designer.
Each combines a filtered sawtooth, a short breath and a quieter sustained noise layer.
**Vowel Ah** plays an octave down to bring high melodies into a lower register.
The five resonances are inspired by the
[Csound vowel tables](https://csound.com/docs/manual/MiscFormants.html).
Drag the center frequency, bandwidth or level of each band to shape the vowel.
Choose **B** or **D** for a rounded or bright burst, **M** or **N** for a hum,
**L** for a smooth start, **H** for breath or **T** for a sharper puff.
**Transition** sets how quickly the first two resonances move into the vowel
(20–150 ms). A short attack and a little noise help the burst come through.
Each note in a chord has its own onset. Connected legato notes share one.
Choose **None** for just the vowel. The sound stores these settings.

Mix at 0% bypasses the bank while retaining edits. At 100% only the filtered
sound passes through. **Remove** deletes the settings from the draft.

In **Pitch**, set **Vibrato** depth in cents, rate in Hz and delay in ms.
**Pitch scoop** sets how far below the note to start and how long the rise
takes. 100 cents equals one semitone. Set either depth to zero to turn it off.
These controls work without formants. Pitched layers move together and
connected legato notes continue the same vibrato without a fresh scoop.

**Body resonance** blends six damped resonances into the filtered voice mix.
Each synth processes its voices together. Zero bypasses the effect. The piano
starts at 24%. Higher settings can increase peak levels.
**Gain** scales the combined layers after normalization. **Fade** sets an
exponential decay rate per second. **Treble** adds extra decay per kHz of
note pitch. Set both rates to zero to leave decay entirely to the envelope
and individual layers.
Use **×** to remove any layer while keeping at least one. Keyboard waveform
shortcuts change the first layer.
Save the character to keep a pitched role, or save the drum kit first for drums.
Studio reads older single-waveform and A/B patches. Each legacy `Piano`
expands to 13 layers and counts toward the 16-layer limit. New files store only
the active layers in the `oscillators` array. Rebuild the figurine binary
with this engine before using the updated library on a Pi.

## Kick drum

Choose **Kick** from the Preset dropdown for a low, decaying sine hit with a quick
pitch drop. The played key sets the body pitch. For example, MIDI note 36
produces C2 near 65 Hz. Drum kits can map a trigger key to a different body
pitch using `play_pitch`. The bundled kits map key 36 to A2 (MIDI 45). The preset uses a 1 ms attack, 320 ms decay, zero sustain, and 120 ms
release. Tap keys in polyphonic mode for separate hits. Holding a key lets the
hit decay to silence. **7** selects the Kick waveform without changing ADSR or
octave settings; the preset configures the complete sound.

## Noise percussion

**5** selects broadband white noise. Its sound is independent of key pitch.
**6** selects filtered noise: a broad band-pass filter follows the played note's
frequency. Lower keys sound darker and higher keys brighter; Shift/Control octave
changes also move the filter. Each voice has its own noise generator and filter.

For a short snare/hat-like hit, try Attack **0 s**, Decay **0.08–0.15 s**, Sustain
**0**, and Release **0.02–0.05 s**, then tap keys in polyphonic mode. Noise decays
to silence even if the key stays held. These are simple noise-based percussion
sounds, not full drum models. Noise voices provide no periodic reference for display stabilization.
The filter uses the unity-peak band-pass design from the
[W3C Audio EQ Cookbook](https://www.w3.org/TR/audio-eq-cookbook/).

## Record synchronized loop tracks

1. Choose **BPM** (30–300, including decimals). You can change it while playing
   or recording; the loop stays at its current beat. Set **Beats** (1–256) while stopped.
2. Leave the Click strip unmuted (the default), or press its **M** button. It ticks during recording and playback, with an accent
   at the beginning of each loop. Muting it does not move the loop clock.
3. Press **Play** to start the loop clock and click. Any existing take also plays.
4. Press **Record** on a track to arm its take. Recording starts at the **next loop boundary**,
   so you can use the remaining beats as a count-in.
5. After one full recorded loop, recording automatically becomes repeating playback.
6. Press **Stop** to stop and rewind, canceling any armed recording. To replace a take,
   press Play and then that track’s Record button again. Changing BPM, including during playback or recording, preserves
   the takes and changes their playback speed without changing pitch. Changing the
   beat count still clears the takes when playback starts.

Use **Add track** for another independent loop. New tracks join the current sample
clock without restarting it. Each Audio Mixer track strip has **Record**,
**Delete**, recording-input and synth selectors, **Volume**, **Mute**, and **Solo**. Muted tracks keep
their place, and recording one track leaves
other takes playing. Each armed track records only its assigned input on the next boundary;
several tracks can record the same input simultaneously. Delete removes only that track and lets its release tails
fade out. Track and synth IDs use `u8` (1–255). Deleted track IDs can be reused; adding
a track or synth when all IDs are occupied shows a message instead of wrapping or
panicking. The track cards scroll horizontally; practical limits depend on CPU and memory.
New track storage is prepared on the UI thread, and deleted storage is reclaimed
there after its release tails finish.

Tempo can change while running; loop length in beats is editable while stopped. The progress bar follows the audio
sample clock. The first version records notes only, with your actual timing;
there is no quantization or overdubbing within a track. The click is never recorded. You can play
live over the loop; releasing a live key does not release its loop counterpart.
Notes held at the recording boundary get recorded releases, and the monitored
live take releases as playback begins. Release tails can overlap loop passes.
Takes have a bounded capacity of 1,024 incoming events plus space to finish held
notes. Additional presses beyond that limit are omitted from the recording.
Closing the window stops both instruments and the click.

`engine/src/transport.rs` owns the shared sample clock. `engine/src/live_engine/mod.rs` routes live
notes, manages tracks, and mixes playback. `engine/src/looper.rs` stores each take and
follows the transport position. `engine/src/metronome.rs` generates the shared click.

## Render the demo

```sh
cargo run -- --wav
```

Writes the existing legato sawtooth demo to `wave.wav` as mono, 32-bit float audio.
You can also select live mode explicitly with `cargo run -- --live`.

## Check the project

```sh
cargo fmt --all --check
cargo check --workspace
cargo test --workspace
```

## Track selection and solo

Click a track row to select it (the track name is highlighted) and edit its linked
synth. Changing its synth assignment changes loop playback; live keyboard sound
is determined independently by the note patchbay. Choosing a synth directly
clears the track selection without rerouting or releasing held notes.

Use **Solo** to hear only soloed loop tracks. Multiple tracks can be soloed together;
**Mute** still silences a soloed track. Live keyboard playing remains audible; the click follows solo selection. Solo and mute do not pause recording or playback timing. Solo settings
are included in saved projects; older projects start with solo off.

Open **☰ → How to** in the top-right corner for keyboard controls. Close the
help with **Close**, Escape, or a click outside the modal.

Song file version 4 adds optional WAV recordings and stores the name, instrument type and optional drum map on each track. Omitting `role` selects Auto. Optional mixer slots preserve shared routing. Versions 1 through 3 still load. The network and recovery snapshots keep their existing version 2 format.

The main view displays save/load results. Loading leaves the loop stopped; press
**Play** to hear the loaded recording.

## Resource limits

The main build targets smaller computers: eight voices per live synth/track and
1,024 recording events plus 256 reserved release slots per track. Event buffers
reserve about 20 KiB per track instead of the previous 260 KiB. Track and synth
IDs use one byte each, with at most 255 of each; exhausted IDs show an error
instead of wrapping or panicking. Deleted track IDs can be reused.

Eight simultaneous notes fit in each voice pool; further notes steal voices and
show a voice-limit error in the main view. Project validation errors identify the
setting and its allowed range; ID exhaustion and recording overflow are also
shown as errors. Editor controls prevent values outside their allowed ranges.
Additional recording presses are omitted when the event limit is reached; the
track shows a **Recording full** error until a new take is started.
Projects exceeding the recording capacity are rejected on load. The saved
`dammit.json` recording fits these limits. The WAV demo retains eight
voices and its existing behavior.

Use `cargo run --release` for optimized playback. Release builds enable thin
link-time optimization and a single code-generation unit. Oscilloscope processing
checks solo status once per sample rather than rescanning all tracks for each
track. These reductions are not a hardware performance guarantee: the current
CPAL/egui desktop application requires an OS, audio device, and graphics support.
A microcontroller port would need a separate audio/UI backend.

## Audio mixer and output routing

The **Audio Mixer** is open by default below the transport controls. The inputs are each loop track, each live
synth voice pool (shown as **Live: name**), and the click. This is audio routing;
note routing is configured independently in the Inputs section.

The mixer uses a horizontally scrolling bank of narrow channel strips, followed
by bus/output strips. Track input and synth slots sit above routing selectors.
Choose a bus under **ROUTE TO**, or **None** to disconnect that route. An empty
None slot lets you add another destination without replacing existing routes.
The routing slots scroll when needed.

Choose **Mix bus** to edit that bus’s send gain and pan. Track vertical faders
control track volume; live-synth and click faders control their selected bus send.
Pan knobs sit above the faders, with meters beside them, M/S buttons below, and
colored channel nameplates at the bottom. Drag pan vertically, use left/right
arrows while focused, or double-click to center. Double-click a fader for unity
(0 dB). Pan uses unity gain at the center and fades the opposite side toward
either edge. Other bus mixes stay active when changing the selected Mix bus.

Track volume, mute, and solo apply before sends. Live synth monitoring remains
independent. The click has its own M/S buttons and participates in solo selection.

Each bus strip has a name, mono/stereo selection, vertical level fader, mute,
hardware output assignments, and a segmented live level meter with a separate held peak readout. Stereo buses have separate left/right output
selectors; mono buses use one output. **None** disconnects an output. Several
buses can sum into the same physical output, with clipping applied only after
summing. Reduce gains if the clipping error appears; **Reset peaks** clears it
and the peak meters. Editing the mixer also resets its meters.

For example, to route tracks 1, 2, and 3 to hardware outputs 4–5:

1. Select a device exposing at least five channels in **Audio output** above the mixer.
2. In Mixer, create a stereo bus and select left output **4**, right output **5**.
3. Choose that bus in the **ROUTE TO** slots on tracks 1, 2, and 3.
   Set their Master routes to None if those tracks should play only on 4–5.

**Add bus** creates a disconnected stereo bus. You can rename or delete buses;
deleting one removes its sends. The last bus cannot be deleted. There are at most
8 buses and 32 total hardware channels across active devices. Limit errors are displayed in the mixer. Changes
apply during playback without restarting the loop clock or retriggering notes.
The app opens supported PCM output configurations up to 32 total channels
at each selected device’s supported sample rate. The UI shows the actual channel count;
unavailable hardware channels cannot be selected. The default Master sends all
sources to outputs 1–2 (or output 1 on a mono device), preserving existing levels.
New tracks and live synths initially send to the first bus. Deleted track sends
are retained internally for release tails; a reused track ID starts with the
first-bus routing again.

Use **Save** or **Load** on the Mixer tab to store and recall a mixer profile.
Profiles contain buses, gain/mute, sends, pan, and device assignments. Loading a song keeps
the current mixer. The bundled songs have matching profiles in `data/mixers/`.
Missing devices fall back to Default with a warning. Invalid channel assignments
on connected devices are rejected, preserving the current session. Mixer configuration is prepared on the
UI thread and swapped into audio between buffers; the previous mixer is reclaimed
on the UI thread. Render calls use bounded arrays with no routing allocations or
locks. The visualizer shows the average of the actual output channels, so signals
routed to only some channels appear quieter in the display. WAV mode still
renders the built-in mono demo separately.

## Inputs, synth cards, and recording console

The app has four hardware-inspired sections: an input patch panel, synth front
panels and a unified recording/mixing console. The waveform monitor remains
outside the Synths collapse control so it stays visible with those cards folded.

**Inputs** starts with one named input using **Upper Keys**. **Add input** creates
another disconnected input. Each input can use Upper Keys or Lower Keys; several
inputs may use the same keyboard mapping. Each physical press is delivered to
all inputs using that mapping, with separate note ownership. Edit names to keep
same-type inputs distinguishable. Use **To synths** checkboxes to connect an input
to zero or more synths. `MAX_INPUTS` and `MAX_SYNTHS_PER_INPUT` in `config.rs`
default to four inputs and four destinations per input. Limit errors appear in
the UI and invalid saved configurations are rejected.

- **Upper Keys:** A/W/S/E… chromatic mapping.
- **Lower Keys:** `Z X C V B N M , . /` play C/D/E/F/G/A/B/C/D/E, without overlapping physical keys.
- Both support Shift up an octave and Control down; both together cancel the shift.

Removing or changing an input releases its held notes without disturbing the
other inputs. Removing an input also disconnects it from recording tracks.
Removing a synth connection releases only that input’s notes on that synth;
adding a connection affects future presses. Focus loss releases all live inputs,
leaving loop playback running. Generic input IDs are bytes; live note identities
pack input and key IDs into two bytes. The shared held-note limit is 256 and all
live note storage is reserved before audio processing.

**Synths** shows a box for every synth, including name, connected inputs and their
types, preset, waveform, amplitude, voice mode, octave shift, and envelope controls.
Cards scroll horizontally, with all settings visible without selecting a synth dropdown.
Select a card for waveform shortcuts and new-track defaults; selection never
reroutes live notes. New synths start disconnected. Each input may play several
synths, and multiple inputs may share one synth safely.

**Audio Mixer → Record input** chooses a configured input, or None, for each
track. The assignment is fixed during an active take. Tracks record only note
events from that input, including held notes at the recording boundary. Their
linked synth settings generate playback audio in real time, which feeds each
track’s mixer input. Live synth audio feeds its own mixer inputs independently.
There is no stored-audio recording layer. Connect an input to a track’s playback
synth if you want the same sound while recording. Once the take starts looping,
monitored notes from that input release while unrelated inputs keep playing.

Projects save input definitions, connections, instrument roles, track input assignments, and note events. Mixer profiles store audio routing. Older projects get one Upper Keys
input connected to the previously selected synth. Early two-keyboard routing
projects without input definitions also restore their second Lower Keys input.
MIDI connections are not implemented yet; other input types can be added to this
model later.

Mixer level bars rise with the signal and fall smoothly during silence, using a
sample-rate independent 180 ms release time constant. The separate **PEAK**
number and clipping indicator hold until **Reset peaks**. Metering does not change
the audio or its envelope.

Every loop track has one live meter in its mixer strip, after track volume,
mute, and solo, before bus sends. Selecting another bus does not change the
channel meter. Live keyboard monitoring remains on separate synth strips. Track and bus meters fall during
silence; bus PEAK readouts hold until reset.

Recording controls and audio controls share a track strip visually. The looper
still owns note-event recording and transport; the mixer owns audio routing,
sends, buses, and levels. Play, Stop, BPM, beats, click, and Add track sit above
the console. Live synth and click strips have no recording controls.

Each synth card has an independent waveform and **Amplitude** control (0–1,
default 0.5). Amplitude changes scale its live voices and linked loop playback
immediately, including held notes and release tails, without restarting their
phase, envelopes, or loop timing. Track volume and mixer gains remain separate.
Live sound edits, including amplitude, last for the session. Track volume is saved with the song.

The oscilloscope has two reusable pieces: `oscilloscope.rs` captures sample
history and trigger marks, while `scope_ui.rs` draws any sample slice. Capture
windows can be configured independently of the display’s gain and height. Neither
piece depends on synth, track, or mixer types, and capture still skips a busy UI
without blocking the audio callback. Silent synths do not provide trigger references.

Expanded synth cards scroll horizontally, like the mixer. Each card shows a live
waveform of its own synth plus linked loop tracks, before bus routing. The global
scope continues to show the combined output. Per-synth capture batches samples
and skips a busy display without blocking the audio callback.

Console buttons use compact symbols: ▶ Play, ■ Stop, ● Record, M Mute, S Solo,
and × Delete. Hover for descriptions. IN selects the recorded note source; SYN
selects the playback synth. Track volume faders and meters align with bus strips.

The console uses a Logic-inspired channel-strip arrangement with gray panels,
rotary pan controls, aligned vertical faders, segmented meters, and bottom
nameplates. Scrolling uses the scrollbar or wheel so dragging controls does not
accidentally move the channel bank.

The Click strip has M (mute) and S (solo) instead of a transport checkbox.
Click solo silences unsoloed loop tracks; soloed loops silence an unsoloed click.
Multiple solos combine, and mute always wins. Click mute/solo are saved with the
project; older recordings default to click solo off. Live keyboard monitoring
remains independent of this solo group.

Live synth strips have individual meters that follow their own voices, including
release tails, and decay smoothly to silence. They exclude linked loop playback,
which has its own track meter. Channel meters are independent of selected bus sends.

Choose **Default output** above the mixer to select the default device and engine
clock source. **Refresh** rescans connected devices, including Bluetooth speakers.
Each bus has a **DEVICE** selector: Default follows that selector, while a named
device routes the bus to that physical device independently. L/R output numbers
are local to the chosen device. For example, assign Master to the laptop and a
second bus to a Bluetooth speaker, then choose those buses in channel ROUTE TO
slots. Multiple buses can share one device, or use different devices at once.

Mixer profiles store explicit bus device IDs.
On mixer profile load or Refresh, missing bus devices fall back to the current app
Default output with a visible routing warning. If the app default disappeared,
the system default (or another usable output) is chosen. Fallback channel
assignments adapt to the replacement, including mono outputs. Connected-device
routes are preserved. Fallback changes are saved only when you save the mixer profile.
Other invalid hardware channels show an error and preserve the running output.
Opening all new streams must succeed before replacing the previous group. The app does not change the OS default.
The Default output selection itself remains session-local.

`audio_output.rs` owns device discovery and streams. One master callback renders
the engine once; follower callbacks consume bounded single-producer/single-
consumer buffers from `output_buffer.rs`, without waiting or advancing the
musical clock. Independent device clocks use adaptive linear interpolation to
follow buffer fill. The master bypasses conversion when rates match. Buffers
have bounded capacity, with defaults in `config.rs` and session controls in the UI; failures are reported there.
Bluetooth and laptop devices can have different hardware latency, so their
sound is not guaranteed to arrive simultaneously. Brief gaps can occur when
reconfiguring streams. The global scope shows all routed channels together.

Inputs and Synths are independently collapsible and both start collapsed. The
voice-limit warning is fixed at the top and persists after note release, focus
loss, or Stop until Dismiss is clicked. Voice stealing behavior is unchanged.

For steadier Bluetooth playback, output streams request 1,024-frame hardware
buffers (clamped to device support), with an 8,192-frame queue and 2,048-frame
reserve per follower. This trades additional latency for scheduling headroom.
Select laptop speakers as Default output to use their clock while leaving the
Bluetooth devices selected explicitly on their buses. Wireless dropouts outside
RustSynth are not repaired by these buffers.

### Bluetooth and audio settings

Open **☰ → Audio settings & health** for output selection, buffers, and diagnostics.
Use **Back to synth** or Escape to return; playback and monitoring continue. Presets range from
Low latency to Extra safe. Device buffer, queue capacity, jitter reserve, and
clock-drift correction apply to all active outputs. Device buffer requests are
clamped to hardware support; each secondary output has its own queue and clock
correction. Invalid or oversized combinations show an error before allocation.

Changes remain drafts until **Apply audio settings**. Apply and **Reconnect
outputs** reopen the stream group while preserving the musical engine. A failed
apply keeps the previous settings and streams running. **Restore defaults**
resets the draft; **Reset counters** clears accumulated health counters. Settings
are session-local and do not alter saved songs or output routing.

Per-device diagnostics show requested and actual callback sizes, device rate,
driver-reported latency, queue fill and duration, rate correction, missing or
dropped frames, and skipped clock callbacks. Queue + driver latency is an
estimate, not an acoustic measurement of Bluetooth delay.

The live engine now defaults to 44,100 Hz (`LIVE_SAMPLE_RATE`). Devices use that
rate when available; other supported device rates are converted at the output.
Engine and device rates are displayed separately in the settings panel.

On macOS, **Start Bluetooth monitor** in this panel reads live `bluetoothd` logs
on a background thread. It shows queue-full drop messages, other packet flushes,
and the latest retransmission percentage and RSSI for each reported connection
handle. These are system-wide diagnostics, separate from RustSynth's buffer
counters. Counts begin at start/clear; they count log messages, not lost PCM
frames. Names may be hidden, handles may change on reconnect, and absent or
stale reports are not evidence of a healthy connection. The monitor retains up
to `MAX_BLUETOOTH_LINKS` handles and warns when this limit is reached.
Monitoring is opt-in, stops when the app closes, and does not enable privileged
logging or change Bluetooth settings. Restricted log access is reported in the
panel. **Stop Bluetooth monitor** leaves the last readings visible.

### Manual delay compensation

Each mixer bus has a **DLY** control in milliseconds. **Audio settings & health →
Output delays** adds a separate delay to every channel of a physical device.
The two values add: a 130 ms bus delay and 20 ms output delay produce 150 ms of
additional delay. They do not replace hardware, Bluetooth, or queue latency.
Both default to zero, accept up to `MAX_AUDIO_DELAY_MS` (500 ms), and save with
the mixer profile.

Use two buses to the MacBook for immediate live monitoring and delayed recorded
playback. The `hey_jude` mixer profile routes tracks 2 and 4 to TV Left,
3 and 5 to TV Right, and 1, 6 and 7 to **Recorded MacBook**. The drum kit
plays on track 7. Live synths use **Live MacBook**. All saved delays currently default to zero.

Delay buffers are allocated before rendering, at the engine sample rate, only
for nonzero delays. Delay or routing edits can clear queued audio briefly;
ordinary level/send edits retain compatible queued samples. Musical note timing
and recording positions do not change.

Bus **S** buttons solo one or more buses; other buses become silent. **M** still
mutes a soloed bus. Bus solos are independent of track solos, preserve routing,
and save with the mixer profile.
