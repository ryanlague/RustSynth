#!/usr/bin/env bash
# Disposable GitHub-hosted VM only. Never alter a developer's system service.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted ]]
[[ ! -e /etc/systemd/system/bandmates.service ]]
umask 077
lab=$(mktemp -d)
root="$lab/device"
mkdir -p "$root/.figurine" "$lab/bin"
cp target/debug/updater "$root"
cp target/debug/{figurine,figurine-check} "$lab/bin/"
openssl rand -hex 32 > "$lab/key"
key=$("$root/updater" public-key < "$lab/key")
printf '{"public_key":"%s"}\n' "$key" > "$root/updater.json"
echo '{"hardware":"development","character":"Robin"}' > "$root/.figurine/device.json"
for kind in software content; do
    src=.
    if [[ $kind == software ]]; then src=$lab; fi
    "$root/updater" pack --kind "$kind" --version 1.0.0 --requires '^1' \
        --hardware development --source "$src" --output "$lab/releases" < "$lab/key"
done
"$root/updater" --root "$root" provision --from "$lab/releases"

# A bad configuration must fail before the service is installed.
installer=(sudo python3 deploy/systemd/install.py "$(id -un)" "$root")
echo '{"network":"hotspot"}' > "$root/.figurine/preferences.json"
if "${installer[@]}" > "$lab/preflight.log" 2>&1; then
    echo "Unexpectedly installed a hotspot in automatic mode"
    exit 1
fi
grep -q "Automatic discovery uses the existing LAN" "$lab/preflight.log" || {
    cat "$lab/preflight.log"
    exit 1
}
[[ ! -e /etc/systemd/system/bandmates.service ]]
echo '{"network":"existing"}' > "$root/.figurine/preferences.json"

# Isolate discovery from the runner's network. Start before a LAN route exists.
sudo ip netns add bandmates
sudo ip -n bandmates link set lo up
echo 'pcm.!default { type null }' > "$lab/asound.conf"
sudo mkdir -p /run/systemd/system/bandmates.service.d
sudo tee /run/systemd/system/bandmates.service.d/test.conf >/dev/null <<UNIT
[Service]
NetworkNamespacePath=/run/netns/bandmates
Environment=ALSA_CONFIG_PATH=$lab/asound.conf
UNIT
diagnose() {
    echo "Test failed on line $1"
    sudo ip -n bandmates route
    sudo ip netns exec bandmates ss -lunt
    sudo systemctl status bandmates --no-pager || true
    sudo journalctl -u bandmates -b --no-pager -n 80
}
trap 'diagnose $LINENO' ERR
"${installer[@]}"
systemctl is-enabled bandmates
property() { systemctl show bandmates --property="$1" --value; }
controller() {
    sudo ip netns exec bandmates runuser -u "$(id -un)" -- \
        "$PWD/target/debug/controller" --address 127.0.0.1:9000 "$@"
}
wait_ready() {
    for _ in {1..30}; do
        if controller version 2>/dev/null | grep -q Robin; then return 0; fi
        sleep 1
    done
    controller version || true
    return 1
}
initial=$(property MainPID)
sleep 3
sudo ip -n bandmates link add test0 type dummy
sudo ip -n bandmates addr add 192.0.2.1/24 broadcast + dev test0
sudo ip -n bandmates link set test0 up
sudo ip -n bandmates route add default dev test0
sudo ip -n bandmates route get 255.255.255.255
wait_ready
controller version
# Reinstallation must not restart an already healthy player.
"${installer[@]}"
[[ $initial != 0 && $(property MainPID) == "$initial" ]]
controller end-session
sleep 8
[[ $(property ActiveState) == inactive && $(property Result) == success ]]

# A stop must release the audio process, port and supervisor lock.
sudo systemctl start bandmates
wait_ready
player=$(pgrep -P "$(property MainPID)" -x figurine)
sudo systemctl stop bandmates
[[ $(property Result) == success && ! -d /proc/$player ]]
sudo systemctl reset-failed bandmates
sudo systemctl start bandmates
wait_ready

# Simulate a crash and then a persistent startup failure.
old=$(property MainPID)
kill -KILL "$(pgrep -P "$old" -x figurine)"
sleep 1
wait_ready
[[ $(property MainPID) != "$old" ]]
mv "$root/.figurine/device.json" "$root/.figurine/device.disabled"
kill -KILL "$(pgrep -P "$(property MainPID)" -x figurine)"
# Some systemd versions retain the last process exit reason when the
# start limit is reached. Check the stopped state and retry count directly.
for _ in {1..40}; do
    if [[ $(property ActiveState) == failed ]]; then break; fi
    sleep 1
done
[[ $(property ActiveState) == failed && $(property NRestarts) == 4 ]]
sleep 6
[[ $(property ActiveState) == failed && $(property MainPID) == 0 ]]
mv "$root/.figurine/device.disabled" "$root/.figurine/device.json"
sudo systemctl reset-failed bandmates
sudo systemctl start bandmates
wait_ready
sudo systemctl disable --now bandmates
[[ $(property ActiveState) == inactive ]]
