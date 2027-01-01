# Figurine endurance test

From the workspace root on macOS or Linux, run

```sh
cargo run --release --locked -p simulator -- endurance > endurance.jsonl
```

This runs eight real figurine sessions in one simulator process. Discovery and
TCP traffic stay on loopback. Synthesizers render to software clocks without
opening speakers. The runner never starts the web server or writes device
settings. It uses the system `ps` command to sample the simulator process.

For a quick run, use `--seconds 5`. The duration controls the uninterrupted
eight-player portion. Startup, joins and fault recovery take extra time.
To check unrestricted leadership transfers, add `--unrestricted` after
`endurance`. For example,

```sh
cargo run --release --locked -p simulator -- endurance --seconds 5 --unrestricted > endurance-free.jsonl
tail -1 endurance-free.jsonl
```

## Scenario

1. Start Linnet alone playing `fur_elise`. Add alternating Thrush and Linnet
   players one at a time. Every player must get a part even when tracks run out.
2. Pause, resume, set tempo to 85%, set master volume to 65% and switch to
   `bwv_847`. Observe continuous playback with all eight players.
3. Inject an audio error, restore audio, disconnect and rejoin the last player,
   then cut and restore its network link. Disconnect warnings are expected here.
4. Transfer leadership to Thrush. In ownership mode the new leader gets the
   lead on `night_drive` and waits for play. In unrestricted mode the band
   keeps playing `bwv_847`.
5. Cut power to the original network host. Check that the remaining band
   elects one host, stops playback and retains the volume setting. Rejoin the
   original host, play again, stop and end the session.

The companion command `cargo test --locked -p simulator` also exercises
simultaneous starts and host or conductor loss during scheduled changes.

## Reading the report

Progress goes to stderr. Stdout contains one JSON object per line, so partial
measurements survive interruption. The start record identifies the checkout
and mode. Step records show confirmed milestones. Sample records capture
the following values about once per second during continuous playback.

| Field | Meaning |
| --- | --- |
| `cpu_percent` | Process CPU reported by `ps`. Averaging differs across operating systems. |
| `rss_kib` | Resident memory for the entire simulator in KiB. |
| `beat_spread` | Largest pairwise difference in displayed beat positions, accounting for loop wrap. |
| `players` | Each slot's beat, cumulative rendered blocks, slow blocks and audio error count. |

A slow block took longer to render than its 10 ms audio duration. Counts
start when each device starts. The software clock can catch up after a delay.
Only tests on physical outputs can measure actual hardware underruns or
audible synchronization. Status frames arrive asynchronously, so a small
beat spread is expected even when audio lines up.

Require a zero exit code and a final `summary` record with `passed: true`.
A failed command, an unconfirmed transition after 20 seconds, or a stalled
renderer, frozen beat, unexpected connection change or audio error during
continuous playback fails the run. CPU, RSS change, slow blocks and beat
spread are measurements for comparison. A rise in RSS alone does not
establish a leak. Compare repeated runs on the same machine and build profile.

## First laptop baseline

On 2027-01-01, revision `9e89ac5` passed a 1,800-second run on macOS
arm64 in release mode. The conductor and seven bandmates completed
1,440,005 stereo blocks between the first and last of 1,801 samples.
There were zero reported stream errors during continuous playback and
five blocks over 10 ms. Peak process CPU was 34.4%, peak RSS was
13,840 KiB and maximum displayed spread was 0.110 beats. Other local
tests ran during part of the trial. These numbers are a functional baseline,
not isolated benchmarks or limits for the Pi.

The unrestricted variant passed with eight seconds of continuous playback.
The long run logged two already-disconnected socket warnings after stop.
The runner now waits for each session worker to finish before disposing of it.
