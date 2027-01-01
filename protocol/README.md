# Figurine wire protocol

A device needs a reliable, ordered, bidirectional byte stream. The current
adapter uses TCP on port 9000 by default. Each player keeps a connection open.
Each controller command opens a separate connection, even on a playing device.
A packet-based adapter must supply ordering, reassembly and reliable delivery.

Read exactly the stated number of bytes, allowing for partial reads. Send each
message promptly without waiting for the next write. All multibyte numbers
are big-endian. Tags are ASCII and `\n` means one LF byte. Fields follow one
another without spaces, separators or padding.

## Control a session

A phone acting only as a remote can implement just this section.

| Request | Bytes |
| --- | --- |
| Host version report | `VERS1\n` |
| Whole band version reports | `VERA1\n` |
| Session status | `STAT1\n` |
| Remove bandmate | `DROP1\n` followed by a one-byte player ID (2–255) |
| End session | `ENDS1\n` |
| List library | `LIST1\n` followed by a category tag |
| Volume | `VOLM1\n` followed by a target tag, player ID and percentage |
| Playback | `PLAY1\n` followed by one tag below |
| Change song | `SONG1\n`, one unsigned byte for the UTF-8 byte count, then the song ID |

Version requests return a normal acceptance or error. On acceptance, read a
u16 byte count followed by the UTF-8 report. The host queries connected
players for the whole-band request. Update discovery and downloads use a
[separate service](../docs/figurine-updates.md).

Volume takes effect immediately. Send `M` for master or `L` for limit with ID
zero, or `P` with a connected player's nonzero ID. The ID and percentage
(0–100) are each one unsigned byte.

For a timing override, replace `PLAY1\n` with `PLAY2\n` or `SONG1\n` with
`SONG2\n`. Insert one schedule byte immediately after the greeting, before
the usual payload. Use `I` for immediate, `N` for next note, `B` for next
beat or `L` for loop boundary. The original greetings default to loop
boundary for song selection (including next and previous) and immediate
for other playback actions.

Leadership transfer uses `L` followed by a nonzero u8 player ID and has no musical deadline.
The tempo request uses the tag `%` followed by a single u8 percentage (25–200, normal speed 100).
The other tags are `P` play, `H` pause, `S` stop, `T` toggle, `N` next song and
`B` previous song. Use a bare song ID such as `dammit`, without a path or extension.
A play request in hex is `50 4c 41 59 31 0a 50`.

Read a u16 response length. Zero means accepted. Otherwise read that many
bytes of UTF-8 error text. Close the connection after the reply. An accepted
command may take effect later at a scheduled handoff.

For a list request, use `S` for songs, `C` for characters, `P` for sounds,
`D` for drum kits, `B` for bands or `M` for mixers. After a zero error length,
read a u16 payload byte count and then that many UTF-8 bytes. The names
are separated by LF with no trailing LF. Zero payload bytes means an empty
list. An error has no payload. Listing leaves the session unchanged.

Status returns a u16 byte length and UTF-8 display text after a zero error
length. Removal accepts a departure request for the current player ID.
The player uses its existing musical schedule. Session end bypasses scheduling.
The conductor sends `E` to all players, waits up to three seconds in total,
then replies with success or names any missing acknowledgements. It ends
the session in either case. These controls require a trusted network.

## Automatic discovery

Automatic devices probe UDP 9000 with `BAND1?` and 16 random UUID bytes.
A host replies with `BAND1!` and the same bytes. Connect to its source IP
on TCP 9000. Hosts also broadcast `BAND1!` with their own UUID every two
seconds. When hosts meet, the lower UUID keeps its listener. This assumes
one band per trusted broadcast domain and does not authenticate members.

## Join as a player

1. Send `DEV10\n` followed by the one-byte character ID, one schedule byte
   for joining and leaving (default `N`) and the saved player volume (u8, 0–100),
   followed by a u32 song format version (currently 4). A mismatched format fails admission.
   Hosts also accept legacy `HEL10\n` without the u32. Legacy players never
   receive `I` or `U` and cannot join a song containing recordings. The current
   character IDs are 1 Robin, 2 Wren, 3 Finch, 4 Lark, 5 Sparrow, 6 Starling,
   7 Oriole, 8 Thrush, 9 Linnet and 10 Nightingale. Each file in `data/characters/` assigns a
   unique ID from 1 through 255. Keep the same character, sound and drum kit
   libraries on every participant. The character is identified by ID alone.
2. Read `WELCOME\n`, then a player ID and a character instance number, both
   nonzero u8 values. Player 1 is local to the network host. The musical conductor can change.
3. Read the initial song. Every song is a u32 byte length followed by UTF-8 JSON.
   The Rust player caps this at 64 MiB and validates it against the engine's
   song format. Recorded tracks carry timing and a local WAV filename only.
   Install the same audio assets on all devices. See [example songs](../data/songs/).
4. Read one command tag at a time and follow the table below.

| Tag | Payload | Player response |
| --- | --- | --- |
| `I` | None | Acceptance followed by u16 length and UTF-8 JSON device report |
| `U` | u16 length and hex content digest | `READY\n` after loading the staged library while stopped |
| `V` | Master, limit and player volume (three u8 percentages) | Apply and retain for recovery, no reply |
| `L` | u8 leader ID, u8 owner character ID (0 for unrestricted), u8 stopped flag (0 or 1), u8 tempo percentage, u16 UTF-8 length and song ID | Retain for recovery, no reply |
| `R` | None | Acknowledge as for `E`. Automatic players rediscover the band |
| `N` | Replacement song | `READY\n` after loading |
| `A` | u16 track count, then one u8 ID per track (up to 255) | `READY\n` after preparing the part |
| `S` | None | One leave flag byte (0 stay, 1 request departure), then monotonic player time in microseconds as u64 |
| `P` | u64 deadline, zero-based beat as IEEE 754 f64, then u8 tempo percentage | Schedule the prepared part, no immediate reply |
| `H` | u64 deadline | Schedule silence, no immediate reply. On leader loss this can replace a future change. Confirm only after silence takes effect |
| `C` | None | One byte, 1 if audio has applied the latest handoff, otherwise 0 |
| `E` | None | Send `ENDED\n` after any in-flight replies, then close without reconnecting |

Keep responding after requesting departure. The conductor sends `H` to
silence a playing bandmate at its handoff, then `E` after confirmation.
A lost connection triggers redistribution at the next eligible note.

Deadlines are in microseconds on the same local clock reported for `S`.
The conductor estimates clock offsets from round trips. The player renders
its assigned tracks locally using its own sounds. No audio samples are sent.
