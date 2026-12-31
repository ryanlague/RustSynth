# Automatic startup on a Raspberry Pi

The system service launches the managed updater as a normal Linux user. It
starts the active figurine, which discovers the band on the existing LAN.
There is no terminal or fixed character in the service. Automatic hotspot
selection is still pending.

## Install on a provisioned Pi

Use a dedicated directory outside the source checkout. The examples use
`$HOME/bandmates` and the current SSH account. The account needs read and
write access to the installation, audio access and any configured peripherals.
Use the same directory on every boot. It contains the updater executable,
`updater.json`, `.figurine/device.json` and the provisioned release slots.
For a new Pi, start with [local provisioning](#first-installation-without-github-releases). Keep
the signing seed on the signing machine.

For the first test, use the following device file on a Pi 4 running 64-bit Linux.
Use `pi-zero-2-w` on a Zero 2 W. Choose any installed character with a song.

```json
{"hardware":"pi-4","character":"Robin","input":"remote","status":"off"}
```

Use `existing` in preferences or omit the network setting. Enable the
[physical controls](../figurine/examples/config/pi.json) only once wired.
The service has no interactive login session. Test audio with the same
account and a system-accessible output, especially if desktop audio depends
on a logged-in user.

Stop any manually running figurine first. From the repository on the Pi, run

```sh
root="$HOME/bandmates"
"$root/updater" --root "$root" status
sudo python3 deploy/systemd/install.py "$(id -un)" "$root"
systemctl status bandmates --no-pager
journalctl -u bandmates -b -f
```

The installer runs `"$root/updater" --root "$root" verify-service` as the
service account. You can run that command separately to check the active
release signatures, installed files, character and startup settings without
opening audio, networking or peripherals. Older installations need an
updater with `verify-service` and a signed figurine with `--check-service`
before using this installer.

After those checks pass, the installer validates the unit with
`systemd-analyze verify`, then enables and starts it.
It refuses to overwrite a different unit. Repeating the same installation
is safe. Ctrl-C leaves the log viewer with the service running.

From your laptop, replace the example IP with the current network host.

```sh
cargo run -p controller -- --address 192.168.1.86:9000 version --all
cargo run -p controller -- --address 192.168.1.86:9000 play
```

Check that the player appears once after a Pi reboot, including if Wi-Fi
connects late. The service starts after basic network initialization. The
application retries LAN discovery while connectivity is unavailable.
A running systemd process alone cannot confirm audio or band membership.

## Stop, debug and recover

| Task | Command on the Pi |
| --- | --- |
| Inspect the exact installed unit | `systemctl cat bandmates` |
| Inspect this boot | `journalctl -u bandmates -b --no-pager` |
| Stop until next boot | `sudo systemctl stop bandmates` |
| Start again | `sudo systemctl start bandmates` |
| Reload character or preferences | `sudo systemctl restart bandmates` |
| Stop and disable autostart | `sudo systemctl disable --now bandmates` |
| Restore autostart | `sudo systemctl enable --now bandmates` |

Use the same non-root account to run the managed application in the foreground.

```sh
sudo systemctl stop bandmates
root="$HOME/bandmates"
"$root/updater" --root "$root" run -- --dev
# After exiting the foreground process
sudo systemctl start bandmates
```

An intentional exit, including the controller's `end-session`, stays stopped
until a manual start or the next boot. Stopping playback alone leaves the
service running. Ending a session does not shut down Linux. Use
`sudo systemctl poweroff` for a full system shutdown.

On failure, systemd waits five seconds before restarting. Four starts within
60 seconds exhaust the limit. If the service hits the limit, check the
journal and fix the cause first. Then run

```sh
sudo systemctl reset-failed bandmates
sudo systemctl start bandmates
```

Restarting the service does not activate a software update staged during
this boot. Reboot the OS for that. For manual repair with `updater watch`,
stop the service first so only one supervisor owns the installation.

To remove the installed unit completely, first disable and stop it, then
remove only `/etc/systemd/system/bandmates.service` and run
`sudo systemctl daemon-reload`. The provisioned data and credentials stay
in the installation directory.

## Tests

Run `python3 -B -m unittest discover -s deploy/systemd` for the template
and installer checks. The [Linux workflow](../.github/workflows/figurine-service.yml)
uses a disposable hosted runner with a separate network namespace, a
temporary signed installation, remote input and a simulated ALSA output.
It checks that invalid settings block installation and that reinstalling keeps
the player running. It starts the unit before the interface comes up and tests the
controller, clean exit, SIGTERM, a killed player and the start limit.
It does not reboot the runner or exercise physical peripherals.

## First installation without GitHub Releases

These optional steps assume a trusted Pi 4 with a checkout at `~/RustSynth`,
an existing Rust build environment and a Mac with the same source revision.
Use an empty destination for a first install. Check that both checkouts have the same `git rev-parse HEAD` and a clean `git status --short`. Do not overwrite an existing
device's settings. Skip this section for an already provisioned Pi.

On the Pi, build the Linux binaries once and reserve a private installation
directory. The first `mkdir` must succeed.

```sh
cd ~/RustSynth
umask 077
mkdir "$HOME/bandmates" && mkdir "$HOME/bandmates/.figurine" &&
cargo build --release --locked --bins -p figurine -p updater &&
install -m 0755 target/release/updater "$HOME/bandmates/updater" &&
echo '{"hardware":"pi-4","character":"Robin","input":"remote","status":"off"}' \
  > "$HOME/bandmates/.figurine/device.json"
```

On the Mac, run from the repository root. Adjust the SSH host and seed path.
Inspect the Pi and its build before signing. The release comes back to the
same Pi and the signing key stays on the Mac. Use a new version for any
subsequent changes.

```sh
pi=figurine-1.local
seed="$HOME/.config/bandmates/signing.seed"
lab=$(mktemp -d)
mkdir "$lab/bin"
cargo build --locked -p updater
scp "${pi}:RustSynth/target/release/figurine" "${pi}:RustSynth/target/release/figurine-check" "$lab/bin/"
key=$(target/debug/updater public-key < "$seed")
printf '{"public_key":"%s"}\n' "$key" > "$lab/updater.json"
for kind in software content; do
  src=.
  if [ "$kind" = software ]; then src="$lab"; fi
  target/debug/updater pack --kind "$kind" --version 1.0.0 --requires '^1' \
    --hardware pi-4 --source "$src" --output "$lab/releases" < "$seed"
done
scp -r "$lab/updater.json" "$lab/releases" "${pi}:bandmates/"
```

On the Pi, finish provisioning and install the service.

```sh
cd ~/RustSynth
root="$HOME/bandmates"
"$root/updater" --root "$root" provision --from "$root/releases" &&
  sudo python3 deploy/systemd/install.py "$(id -un)" "$root"
```

The local setup omits internet and peer downloads. The signed installation
and automatic boot work independently of a release server.
