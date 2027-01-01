# Figurine software checklist

See the [update guide](figurine-updates.md) for the local test and provisioning.
Items that still require live release, power-loss or hardware tests remain open.
Sections 3–8 can progress independently. Check a box when its stated test passes.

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

## 2. Over-the-air updates

Install the updater and a working release when provisioning each device.
After that, each figurine pulls updates for itself. A figurine must remain
playable offline, even if it never reaches the update service.

### 2.1 Hardware definitions

- [x] Add versioned JSON definitions under `hardware/` for the Pi 4 and Pi Zero 2 W prototypes. Record the platform, button wiring and ring specifications.
- [x] Reference a hardware ID from `device.json`. Validate it before opening hardware. Test two characters sharing one definition and preserve existing development launches.
- [x] Keep hardware identity outside replaceable content. Put update preferences in `preferences.json` and keep credentials separate.

### 2.2 Manifests and compatibility

- [x] Define signed manifests with release category, version, platform, supported hardware IDs, bundle location, download and installed sizes, and digest.
- [ ] Declare supported playback protocol versions and software/content compatibility. Test mixed versions and report which devices need updates before starting incompatible playback.
- [x] Enable security, software and content updates independently by default. Test that each opt-out applies to both internet and peer sources and that dependencies cannot bypass it.
- [x] Reject downgrades and incompatible releases. Keep recovery to a known working release available.

### 2.3 Packaging and signing

- [x] Package release binaries and content separately. Run a complete installation outside the source tree without Git, Rust or Cargo.
- [ ] Sign releases and publish them to private GitHub Releases. Provision the trusted verification key with the updater and keep signing keys off devices.
- [x] Provide a dry run showing installed and proposed versions, per-file changes, compatibility and required space for each target.

### 2.4 Standalone updater and internet delivery

- [ ] Install an independent updater executable. Verify it can recover a broken figurine application without launching it.
- [ ] Implement a GitHub Releases source with read-only credentials. Check on startup, when internet connectivity returns and every 24 hours. Back off after failures.
- [ ] Verify signed metadata and bundle integrity regardless of source. Limit background transfer and extraction work so playback continues without audio underruns.
- [x] Reserve free space before downloading and extracting. Count temporary files, pending updates and rollback storage. Skip safely if the update will not fit.
- [x] Retain only the latest verified compatible bundle per category for sharing. Remove abandoned downloads and obsolete bundles without deleting active, pending or rollback installations.

### 2.5 Software activation and recovery

- [x] Stage software and security fixes in an inactive slot. Persist readiness only after verification and extraction finish.
- [x] Activate on the next power-on. Verify stopping playback or restarting the application during the same boot leaves the running release unchanged.
- [x] Confirm a successful startup before accepting a release. On failure restore the previous working software and compatible content without SSH or a retry loop.
- [ ] Preserve identity, preferences, volume, credentials and logs across repeated updates and rollback.

### 2.6 Independent content updates

- [x] Activate compatible content while stopped, without restarting the application. Keep one consistent content version throughout a performance.
- [ ] Defer content requiring newer software until that software is active. Test missing or incompatible songs, characters, sounds and kits.
- [ ] Verify ownership and each character’s instrument choices survive updates. Sharing a bundle must never grant song ownership.

### 2.7 Peer distribution

- [x] Add a peer source using the same verification and installation steps as GitHub. Advertise verified bundles on the local network, including a figurine hotspot.
- [ ] Keep discovery independent of the conductor, band membership and playback protocol. Test exchange before joining and between incompatible playback versions.
- [ ] Choose the newest compatible release across peers. Test source loss, switching to another peer, leadership changes and a band with no internet access.

### 2.8 Failure and endurance tests

- [x] Run repeatable single-device and group updates in temporary installations or Linux VMs. Report the outcome per device.
- [ ] Simulate expired credentials, corrupt bundles, invalid signatures, insufficient storage and interrupted downloads, extraction and activation. Verify offline playback and recovery.
- [ ] Test failed first boot and repeated updates under storage pressure. Confirm the cache stays bounded and rollback still works.
- [x] Keep routine updates invisible. Log failures and show a distinct ring pattern only for persistent problems requiring intervention.

## 3. Automatic startup

- [x] Provide an [installable Linux service](figurine-service.md) with explicit paths, a configurable account and no terminal dependency.
- [x] Start the service in a [Linux VM with simulated peripherals and delayed networking](../deploy/systemd/test_service.sh). Verify it starts once and becomes controllable remotely.
- [x] Verify crashes trigger bounded retries while a deliberate shutdown stays stopped. Check SIGTERM releases resources.
- [x] Document how to inspect logs, restart, disable autostart and run manually for debugging.

## 4. Automated endurance tests

- [x] Run a repeatable, headless scenario with one through eight players, including duplicate characters and more players than tracks.
- [x] Exercise play, pause, resume, song and tempo changes, volume, joins, departures and reconnections during playback.
- [x] Test manual leadership transfer and abrupt host loss separately. Check playback, ownership, lead assignment and retained settings in both modes.
- [x] Inject simultaneous starts, interrupted handoffs, link loss and audio faults. Verify recovery or an explicit bounded failure.
- [x] Run 30-minute conductor and bandmate trials with a dense arrangement. Record the revision, scenario, resource use, errors and final result.

[Runner and baseline results](figurine-endurance.md). These checks use software
clocks and loopback. Physical endurance and acoustic measurements remain open.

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

## Physical checks still required

Keep these open even after the corresponding software tests pass.

- [ ] Power-cycle each Pi with the service enabled. Verify one player appears without login, including when Wi-Fi connects late.
- [ ] Verify GPIO debounce, ring direction and brightness, speaker quality and acoustic volume limits.
- [ ] Measure audible synchronization, long-run drift and recovery across real devices.
- [ ] Test hotspot capacity, range, interference and nearby bands on the target radios.
- [ ] Repeat the endurance trials on the Pi 4 and Zero 2 W. Measure temperature, throttling, power and audio errors.
- [ ] Verify charging, battery readings, physical wake and actual power cut-off with the selected power hardware.
- [ ] Stage an update during playback on each Pi. Check for audible glitches, then power-cycle and verify activation, rollback and offline peer delivery.
