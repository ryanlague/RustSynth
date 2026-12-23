# Figurine Wi-Fi on Raspberry Pi OS

The existing network remains the default. On Linux, `--network hotspot` lets
the conductor create a 2.4 GHz WPA2 network. Bandmates scan for its name and
join automatically. They get IP addresses by DHCP. Both roles use
`192.168.50.1:9000` for the conductor, so omit `--address`.

## Before switching networks

**Switching the Pi's Wi-Fi can disconnect SSH.** Use Ethernet or a local
console for the first run. If using Wi-Fi SSH, start the timed test below
inside a persistent terminal such as tmux and be prepared to reconnect.
Use a separate subnet from any connected Ethernet network. The hotspot
works offline. NetworkManager's shared mode can also share an existing
internet connection with clients. Only share the password with trusted
players and controllers. Anyone on the network can send playback commands.

On each Pi, from the repository root, run these checks as the account
that will run Figurine.

```sh
cargo build --release -p figurine
nmcli device status
nmcli -g WIFI-PROPERTIES.AP device show wlan0
nmcli general permissions
```

The Wi-Fi interface must be managed by NetworkManager and the conductor
needs AP support. Check that Wi-Fi is enabled, the WLAN country is set,
and the account can manage connections, activate Wi-Fi and share protected
Wi-Fi without an interactive prompt. For DHCP, NetworkManager needs its
shared-mode dependencies, typically including `dnsmasq-base` on Debian.
Resolve permission or dependency errors before running unattended.

## One-time credentials

Choose the same private passphrase on each Pi (8–63 printable ASCII
characters, no leading or trailing spaces). Use this in Bash on each Pi.
It prompts without echoing the password. It replaces the dedicated
Figurine password file if present.

```bash
(
  set -e
  umask 077
  mkdir -p "$HOME/.config/rustsynth"
  file="$HOME/.config/rustsynth/hotspot.passwd"
  read -r -s -p 'Band passphrase: ' passphrase
  echo
  printf '802-11-wireless-security.psk:%s\n' "$passphrase" > "$file"
  chmod 600 "$file"
)
```

The file is plaintext and must be private to its owner. Keep it outside
the repository. Both roles use `StoredPairing` to read the credentials once
at startup. Figurine sends the passphrase to [nmcli](https://networkmanager.dev/docs/api/latest/nmcli.html)
through standard input using `passwd-file /dev/stdin`. Reconnects reuse the
same credentials. Restart Figurine after changing the file.

| Optional environment variable | Default |
| --- | --- |
| `RUSTSYNTH_WIFI_SSID` | `RustSynth` |
| `RUSTSYNTH_WIFI_INTERFACE` | `wlan0` |
| `RUSTSYNTH_WIFI_PASSWORD_FILE` | `$HOME/.config/rustsynth/hotspot.passwd` |

Use a distinct SSID and passphrase per band. Use the same SSID across
members. Run one hotspot-mode process per Wi-Fi interface.

## Three-Pi smoke test

1. On Pi 2, start Wren first. It should wait for the exact SSID. The
   five-minute timeout requests a normal shutdown for the first test.

   ```sh
   timeout --signal=TERM 5m target/release/figurine --role bandmate --character Wren --network hotspot
   ```

2. On Pi 1, start Robin. Look for the listening address and Wren's arrival.

   ```sh
   timeout --signal=TERM 5m target/release/figurine --role conductor --character Robin --song hey_jude --network hotspot
   ```

3. Connect the Mac to the RustSynth Wi-Fi using the same password.
   From the repository on the Mac, run the following command. Build
   the controller beforehand if Cargo still needs to download dependencies.

   ```sh
   cargo run -p controller -- --address 192.168.50.1:9000 play
   ```

4. On Pi 3, start Linnet. Confirm that parts redistribute during playback
   and listen for synchronization across the three speakers.

   ```sh
   timeout --signal=TERM 5m target/release/figurine --role bandmate --character Linnet --network hotspot
   ```

5. With Ethernet or console access, temporarily disable Wi-Fi on one
   bandmate, then re-enable it. Check that it rejoins and gets a fresh
   assignment. Check that Ctrl+C on a bandmate leaves the band. Finally
   stop the conductor and verify the previous connections using
   `nmcli device status`. Remove the timeout for ordinary use.

## Manage the band from a laptop

Run `cargo build -p controller` before switching networks. Join the hotspot on your
laptop, then use the conductor address from the repository root.

```sh
target/debug/controller --address 192.168.50.1:9000 status
target/debug/controller --address 192.168.50.1:9000 remove-player --id 2
target/debug/controller --address 192.168.50.1:9000 end-session
```

The examples are independent. Use a current ID from `status` for removal.
Only use these commands on a trusted network. They do not require SSH or
authenticate the controller. On session end the conductor sends all players
the exit command and waits up to three seconds in total for acknowledgements.
The reply confirms receipt only. Cleanup can still fail, and your laptop
may lose the hotspot before receiving the reply. If the controller reports
“outcome unknown”, check connectivity before repeating a command. Rejoin the original Wi-Fi
and verify SSH access. A device that never heard the exit command uses its
own recovery timer once it detects the lost connection.

## Recovery behavior

Hotspot bandmates retry for 120 seconds by default at startup and after
losing a session. Set `--recovery-timeout-secs 300` on a hotspot bandmate
for a five-minute window. On expiry it exits with an error and attempts
to restore the original network. A running Wi-Fi or TCP operation can
finish after this window. Time already spent playing does not count.
The conductor keeps hosting until its session ends.


A bandmate checks for the exact SSID every three seconds while waiting.
It retries temporary TCP failures at the same interval. After joining,
the bandmate can reconnect if the interface is free or falls back to its
original Wi-Fi profile. If a different profile takes over, the bandmate
waits until that connection is released. A silent TCP
failure can take up to the player's 60-second read timeout to detect.
A clean end-of-session message, explicit exit or invalid protocol ends the run.

An explicit authentication failure stops the bandmate immediately. Some
drivers give only a generic activation error or timeout. After three such
failed activation attempts, check the passphrase and interface settings
before starting again. A successful activation resets the count. Waiting
for the SSID and reconnecting TCP do not count against this limit.

The conductor checks Wi-Fi every five seconds and restarts the hotspot
only if the interface is disconnected. If another network is active,
including one automatically selected by NetworkManager, the conductor
leaves it alone. Disconnect that network to let the hotspot resume.
A failed initial hotspot setup reports an error.

Ctrl+C or SIGTERM requests cleanup even while waiting for Wi-Fi.
Allow an in-progress connection attempt to finish. Figurine deletes its
own temporary profile by UUID and tries to reactivate the previous
connection if the interface is free. It leaves another active connection
alone on exit. A forced kill or power loss skips cleanup. To recover,
use a console to inspect `nmcli connection show`, remove the abandoned
`RustSynth-...` profile by UUID, and reactivate your usual profile with
`nmcli connection up uuid YOUR_PREVIOUS_UUID`. The temporary profile
does not persist across a NetworkManager restart.

macOS can join the hotspot manually. For a Mac bandmate, use
`--network existing --address 192.168.50.1:9000`. The Mac does not run
the Linux Wi-Fi commands.
