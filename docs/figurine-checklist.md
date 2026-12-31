# Figurine software checklist

Work through sections 1–5 first. These make the first bench session easier to run
and repeat. Sections 6–9 can also progress on a laptop using simulated devices,
local processes and a Linux VM. Check a box when its stated test passes.

## Already available

- [x] Simulate buttons, rings, batteries, audio faults and network loss.
- [x] Discover players on an existing LAN, redistribute parts and replace a lost host.
- [x] Enforce character ownership by default and support unrestricted playback.
- [x] Control playback and persistent volume from the controller and simulator.
- [x] Provide [standalone checks and CSV diagnostics](../README.md#check-a-figurine-on-the-bench).

## 1. Device configuration

- [x] Load character, input and ring from [read-only device configuration](../README.md#device-configuration). Keep role and file paths as launch arguments.
- [x] Store network and volume in mutable preferences. Import the previous volume file without overwriting it.
- [x] Test precedence across CLI overrides, device settings and built-in defaults. Preserve existing CLI-only launches.
- [x] Reject unknown fields and incompatible settings before opening hardware or changing Wi-Fi. Include field names in validation errors.
- [x] Launch two instances from separate configurations, swap characters and confirm each keeps its own volume. Keep credentials outside shared configuration.

## 2. Deployment from the laptop

- [ ] Define a list of hosts and a dry run that shows the target, software revision and content changes.
- [ ] Package release binaries and required data. Verify the package runs outside the source tree.
- [ ] Deploy to one target or a group. Test against local staging directories or SSH-enabled Linux VMs.
- [ ] Preserve device settings, credentials, volume and logs. Verify a repeat deployment leaves them intact.
- [ ] Interrupt a transfer and fail a startup check. Keep the previous working release available and report the outcome per host.

## 3. Automatic startup

- [ ] Provide an installable Linux service with explicit paths, a configurable account and no terminal dependency.
- [ ] Boot a Linux VM with simulated peripherals and delayed networking. Verify it starts once and becomes controllable remotely.
- [ ] Verify crashes trigger bounded retries while a deliberate shutdown stays stopped. Check SIGTERM releases resources.
- [ ] Document how to inspect logs, restart, disable autostart and run manually for debugging.

## 4. Automated endurance tests

- [ ] Run a repeatable, headless scenario with one through eight players, including duplicate characters and more players than tracks.
- [ ] Exercise play, pause, resume, song and tempo changes, volume, joins, departures and reconnections during playback.
- [ ] Test manual leadership transfer and abrupt host loss separately. Check playback, ownership, lead assignment and retained settings in both modes.
- [ ] Inject simultaneous starts, interrupted handoffs, link loss and audio faults. Verify recovery or an explicit bounded failure.
- [ ] Run 30-minute conductor and bandmate trials with a dense arrangement. Record the revision, scenario, resource use, errors and final result.

## 5. Synchronization diagnostics

- [ ] Report per-player clock offset, round-trip time and actual audio handoff time relative to the target.
- [ ] Compare rendered click positions at the beginning and end of a run using a common simulated clock.
- [ ] Inject known clock skew, jitter and delayed messages. Verify reports distinguish startup offset from accumulating drift.
- [ ] Export a per-player summary and flag missed deadlines. Keep measurement work off the audio callback.

## 6. Playback reliability and performance

- [ ] Test gradual drift correction against fast and slow simulated clocks. Measure residual error and check for discontinuities.
- [ ] Simulate a stalled callback or unavailable output. Retry with backoff, rejoin at the current position and verify only one stream remains active.
- [ ] Benchmark dense songs with lights and diagnostics enabled and disabled. Compare CPU, memory and missed deadlines under constrained resources.
- [ ] Verify muted players keep time, rests remain distinguishable from disconnection and volume limits survive reconnection.

## 7. Networking and pairing

- [ ] Extend [explicit hotspot operation](figurine-wifi.md) to automatic host selection using a fake Wi-Fi provider. Test simultaneous startup, split bands and host loss.
- [ ] Define how a player chooses a band when two are nearby. Test joining, remembering, leaving and forgetting a group without a phone.
- [ ] Test failed pairing, rejected commands from outside the band and recovery to the previous network after setup fails.

## 8. Power and feedback

- [ ] Define a battery and charging input interface. Replay readings for low, empty, charging, full and missing sensors.
- [ ] Simulate sleep, wake, low-battery shutdown and power loss during a settings write. Verify clean recovery without a restart loop.
- [ ] Review ring patterns for waiting, resting, playing, paused, disconnected and charging states. Check that brightness or motion distinguishes them without color alone.
- [ ] Align device and external power logs using timestamps and trial IDs. Test the analysis with simulated readings and missing intervals.

## 9. Content and field updates

- [ ] Detect incompatible protocol and library revisions before playback. Show which devices need updates.
- [ ] Test missing or incompatible songs, characters, sounds and kits. Preserve ownership and each player's sound choices during synchronization.
- [ ] Prototype wireless delivery over a local test network. Validate update authenticity and compatibility before activation.
- [ ] Test corrupt packages, insufficient space, interrupted installation and failed first boot. Restore the last working version without SSH.

## Physical checks still required

Keep these open even after the corresponding software tests pass.

- [ ] Verify GPIO debounce, ring direction and brightness, speaker quality and acoustic volume limits.
- [ ] Measure audible synchronization, long-run drift and recovery across real devices.
- [ ] Test hotspot capacity, range, interference and nearby bands on the target radios.
- [ ] Repeat the endurance trials on the Pi 4 and Zero 2 W. Measure temperature, throttling, power and audio errors.
- [ ] Verify charging, battery readings, physical wake and actual power cut-off with the selected power hardware.
