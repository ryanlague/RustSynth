# Figurine updates

A managed figurine runs under a separate `updater` executable. Each device
pulls signed releases independently, including while the band plays. A normal
`cargo run -p figurine` still works and never installs anything.

## Inspect a band

Point the controller at the network host. Use the host's LAN address for a Pi.

```sh
cargo run -p controller -- --address 127.0.0.1:9000 version
cargo run -p controller -- --address 127.0.0.1:9000 version --all
```

The first command reports the host even if another player leads the music.
The second includes connected players by name and ID. Each report separates
active software and library versions, UTC activation times, staged releases,
hardware, protocol, updater and check health. An unmanaged build can report
an unknown activation time. Dates rely on the device clock. A busy or legacy
player may need a retry or upgrade.

## Reproduce the laptop test

From the workspace root with an available audio output, run

```sh
cargo build --locked --bins -p figurine -p controller -p updater
python3 updater/tests/bench.py
```

This creates disposable keys and two temporary installations, plays muted
audio, stages a library locally and through a simulated GitHub response,
then confirms a late opt-out holds the band on the old library after Stop.
The devices then catch up to a newer common version, reject a signed
library missing a song, and keep running after a simulated GitHub rejection.
The host restarts on the same boot to verify software remains pending.
No GitHub account is needed. For an optimized run, add `--release` to both
the build and the Python command.

To keep a development installation for manual testing, use the same build
and run these commands in one shell. The temporary signing seed is for this
test only.

```sh
umask 077
lab=$(mktemp -d)
root="$lab/device"
mkdir -p "$root/.figurine" "$lab/source/bin"
cp target/debug/figurine target/debug/figurine-check "$lab/source/bin/"
openssl rand -hex 32 > "$lab/signing.seed"
key=$(target/debug/updater public-key < "$lab/signing.seed")
printf '{"public_key":"%s"}\n' "$key" > "$root/updater.json"
echo '{"hardware":"development","character":"Robin"}' > "$root/.figurine/device.json"
for kind in software content; do
  src=.
  if [ "$kind" = software ]; then src="$lab/source"; fi
  target/debug/updater pack --kind "$kind" --version 1.0.0 --requires '^1' \
    --hardware development --source "$src" --output "$lab/releases" < "$lab/signing.seed"
done
target/debug/updater --root "$root" provision --from "$lab/releases"
target/debug/updater --root "$root" status
target/debug/updater --root "$root" run -- --role conductor --address 127.0.0.1:9000
```

Use the controller in another terminal. End the session with the controller
or Ctrl-C. For a subsequent release, sign a new version with the same key.
Inspect the plan before staging it.

```sh
target/debug/updater --root "$root" check --from "$lab/releases" --dry-run
target/debug/updater --root "$root" check --from "$lab/releases"
```

## Provision a Pi

1. Build the updater and figurine binaries for the target 64-bit Linux
   environment. Install the updater outside the slots. Provide the audio
   runtime and `curl` for GitHub access. The device needs no source checkout.
2. Create a private, writable installation directory for the service account.
   Set `.figurine/device.json` using the [Pi example](../figurine/examples/config/pi.json).
   Choose `pi-4` or `pi-zero-2-w` from [hardware](../hardware). Confirm the
   actual GPIO, SPI and ring wiring before enabling peripherals.
3. Provision `updater.json` with the trusted Ed25519 public key derived on the
   signing machine. Replace the placeholders below. Omit `repository` for
   LAN-only devices. Enable peers only after installing certificates.
4. Copy the matching signed software and content assets to a staging directory.
   Run `updater --root /path/to/device provision --from /path/to/releases` once.
   Start via `updater --root /path/to/device run -- --role conductor` or pass
   the usual figurine arguments for the desired network and role. Upgrade
   the network host first when migrating from the old player greeting.

```json
{
  "public_key": "<64 hex digits>",
  "repository": "owner/private-repository",
  "peers": false,
  "reserve_mib": 256
}
```

The user's `.figurine/preferences.json` may include any subset of the following
flags. Omitted flags default to true. Policy applies to both delivery paths.

```json
{"updates":{"security":true,"software":true,"content":true}}
```

## Private releases

Use a different signing seed from the laptop test. Keep it off figurines and
out of Git. Protect the `figurine-release` GitHub environment, restrict it to
reviewed main-branch code and set its `FIGURINE_SIGNING_SEED` secret to the
32-byte seed encoded as hex. The [manual workflow](../.github/workflows/figurine-release.yml)
requires a private repository and an ARM64 runner. It creates a draft by
default. Test both assets on a spare device before publishing.

Each release is one category. Software and security releases both replace
the application binaries and share one increasing software version sequence.
Content releases package the library separately. Give each a unique SemVer
and a compatible range for the other component. For example, software 1.2.0
requiring content ^1 and content 1.3.0 requiring software ^1.2 can run together.
Both constraints, board, platform, protocol and user policy must agree.

Put a repository-scoped read-only token in `github.token` with owner-only
permissions. Use a dedicated private distribution repository if a device
should have no source access. In that case copy signed assets to that
repository separately. The updater reads the first 30 releases, skipping
drafts and prereleases. Keep compatible releases in that window. It checks
at startup, on reconnection and daily, with retry backoff. See the
[GitHub release asset API](https://docs.github.com/en/rest/releases/assets).

## Offline sharing

Install a common private CA's public certificate in `peer-ca.pem`, a distinct
leaf certificate per device in `peer.pem` and its private key in `peer.key`
(owner-only). Use PEM files, a direct CA signature, the DNS SAN
`peer.bandmates.invalid` and client and server authentication usages.
Keep the CA private key offline. Set `peers` to true and restart the supervisor.
Ensure clocks are valid for the certificates.

Allow IPv4 broadcast discovery over UDP and mutually authenticated TLS over
TCP on port 9472 within the trusted network. Devices poll every five minutes.
Any provisioned peer can serve cached releases irrespective of leadership.
Peers never need each other's GitHub credentials. Every recipient verifies
the release signature and payload digest independently. Sharing a package
does not change song ownership.

## Activation and recovery

- Code waits for a different OS boot ID. Restarting the process on the same
  boot leaves it staged. A trial must validate and signal startup readiness
  within the launch timeout of 60 seconds. Failure or interrupted trial
  restores the working pair and quarantines the failed candidate.
- Compatible content waits for Stop and matching staged or active content
  across the band. Pause retains the current library. A legacy or out-of-date
  player can delay activation. Keep the library compatible with installed
  character IDs and ownership. The band reloads without restarting audio.
- Slots, the previous working pair and cached releases live separately from
  preferences and credentials. The updater reserves free space and prunes
  obsolete files. Leave `state.json`, receipts and slot directories intact.
- Check `updater --root /path/to/device status` locally. Persistent failure
  can produce a double violet ring pulse when idle. Use `watch` in place of
  `run` to check and share releases while the application is unavailable.
  Return to `run` for activation. The supervisor, operating system, trust keys
  and unsupported protocol migrations require separate maintenance.

After provisioning, follow the [automatic startup guide](figurine-service.md)
to install the Linux service.

## Before field deployment

Verify a real private release download, ARM64 runtime dependencies, GPIO and
audio startup, reboot recovery after power loss, clock sync, hotspot peer
discovery, storage pressure and audio underruns on both boards. The laptop
test does not exercise those conditions. Track results in the
[checklist](figurine-checklist.md).
