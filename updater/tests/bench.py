"""Opt-in real local processes. Run from the workspace with an audio output available."""
import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import subprocess as sp
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--release", action="store_true", help="use optimized binaries")
BIN = Path("target", "release" if parser.parse_args().release else "debug").resolve()
UPDATER = BIN / "updater"
KEY = secrets.token_hex(32)


def run(*args, secret=False, env=None):
    result = sp.run(args, input=KEY if secret else "", text=True,
                    capture_output=True, timeout=60, env=env)
    if result.returncode:
        raise RuntimeError(result.stderr)
    return result.stdout


def pack(source, release, kind, version):
    run(UPDATER, "pack", "--source", source, "--output", release,
        "--version", version, "--kind", kind, "--requires", "^1",
        "--hardware", "development", secret=True)


def wait(test, workers):
    until = time.monotonic() + 40
    while time.monotonic() < until:
        for child in workers:
            if child.poll() is not None:
                raise RuntimeError(f"Unexpected exit: {child.returncode}")
        try:
            if test():
                return
        except RuntimeError:
            pass
        time.sleep(.2)
    raise TimeoutError("Session never became ready")


def mock_github(tmp, root, release, public):
    """Exercise the GitHub adapter without contacting a repository or reading real credentials."""
    fixture = tmp / "api"
    fixture.mkdir()
    assets = []
    for index, path in enumerate(release.iterdir(), start=1):
        assets.append(dict(name=path.name, size=path.stat().st_size, id=index))
        (fixture / str(index)).symlink_to(path)
    (fixture / "index").write_text(json.dumps([dict(
        draft=False, prerelease=False, assets=assets)]))
    mock = fixture / "curl"
    mock.write_text("""#!/usr/bin/env python3
from pathlib import Path
import sys
base = 'https://api.github.com/repos/example/private/releases'
url = sys.argv[-1]
assert 'Authorization: Bearer fixture_token' in sys.stdin.read()
assert 'fixture_token' not in ' '.join(sys.argv)
if url == base + '?per_page=30':
    name = 'index'
else:
    assert url.startswith(base + '/assets/') and 'Accept: application/octet-stream' in sys.argv
    name = url.rsplit('/', 1)[1]
sys.stdout.buffer.write(Path(__file__).with_name(name).read_bytes())
""")
    mock.chmod(0o700)
    (root / "github.token").write_text("fixture_token")
    (root / "updater.json").write_text(json.dumps(
        dict(public_key=public, repository="example/private")))
    run(UPDATER, "--root", root, "check",
        env=dict(os.environ, PATH=str(fixture) + os.pathsep + os.environ["PATH"]))


def check_service(root):
    def expect_failure(reason, *command):
        try:
            run(UPDATER, "--root", root, *command)
        except RuntimeError as error:
            assert reason in str(error), error
        else:
            raise AssertionError(f"expected {command} to fail with {reason!r}")

    expect_failure("verify-service", "run", "--", "--check-service")
    expect_failure("run --help", "run", "--", "--help")

    config = root / ".figurine/device.json"
    original = json.loads(config.read_text())
    for overrides, reason in [
        ({"character": "UnknownBird"}, "Unknown character"),
        ({"input": "terminal"}, "remote or button"),
        ({"status": "unknown"}, "unknown variant"),
    ]:
        config.write_text(json.dumps(dict(original, **overrides)))
        expect_failure(reason, "verify-service")
    config.write_text(json.dumps(original))

    status = json.loads(run(UPDATER, "--root", root, "status"))
    slot = root / "slots" / status["content_digest"]
    with tempfile.NamedTemporaryFile(dir=slot):
        expect_failure("installed files differ from signed inventory", "verify-service")
    run(UPDATER, "--root", root, "verify-service")


def bench(tmp):
    release = tmp / "release"
    for name in ["figurine", "figurine-check"]:
        (tmp / "bin").mkdir(exist_ok=True)
        (tmp / "bin" / name).symlink_to(BIN / name)
    pack(tmp, release, "software", "1.0.0")
    pack(Path.cwd(), release, "content", "1.0.0")
    public = run(UPDATER, "public-key", secret=True).strip()
    devices = [tmp / "Robin", tmp / "Wren"]
    for root in devices:
        cfg = root / ".figurine"
        cfg.mkdir(parents=True)
        (cfg / "device.json").write_text(json.dumps(
            dict(hardware="development", character=root.name)))
        (root / "updater.json").write_text(json.dumps(dict(public_key=public)))
        run(UPDATER, "--root", root, "provision", "--from", release)

    check_service(devices[0])
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        address = "127.0.0.1:" + str(sock.getsockname()[1])

    def controller(*args):
        return run(BIN / "controller", "--address", address, *args)

    def start(root, role):
        return sp.Popen([UPDATER, "--root", root, "run", "--", "--role",
                         role, "--address", address], stdin=sp.DEVNULL)

    workers = []
    try:
        workers.append(start(devices[0], "conductor"))
        wait(lambda: "Robin" in controller("version"), workers)
        workers.append(start(devices[1], "bandmate"))
        wait(lambda: "Wren" in controller("version", "--all"), workers)
        print(controller("version", "--all"), flush=True)
        controller("volume", "--percent", "0")
        wait(lambda: "Master volume: 0%" in controller("status"), workers)
        controller("play")
        wait(lambda: "Playing" in controller("status"), workers)
        shutil.copytree("data", tmp / "data")
        sounds = tmp / "data/sounds"
        patch = json.loads((sounds / "mellow_bass.json").read_text())
        patch["name"] = "Bench patch"
        (sounds / "bench_patch.json").write_text(json.dumps(patch))
        pack(tmp, release, "content", "1.1.0")
        run(UPDATER, "--root", devices[0], "check", "--from", release)
        mock_github(tmp, devices[1], release, public)
        time.sleep(4)
        before = controller("version", "--all")
        assert before.count("Content  1.0.0") == 2 and before.count("Pending content 1.1.0") == 2, before
        assert "Playing" in controller("status")
        assert "Bench patch" not in controller("list", "sounds")
        # A late opt-out on one device must hold the entire band on its old library.
        prefs = devices[1] / ".figurine/preferences.json"
        settings = json.loads(prefs.read_text()) if prefs.exists() else {}
        prefs.write_text(json.dumps(dict(settings, updates=dict(content=False))))
        controller("stop")
        wait(lambda: "Stopped" in controller("status"), workers)
        time.sleep(4)
        assert controller("version", "--all").count("Content  1.0.0") == 2
        # The second device skips a release. The first must catch up even
        # though it already has a validated offer waiting for the band.
        patch["name"] = "New bench patch"
        (sounds / "new_bench_patch.json").write_text(json.dumps(patch))
        pack(tmp, release, "content", "1.2.0")
        run(UPDATER, "--root", devices[0], "check", "--from", release)
        assert "Pending content 1.2.0" in controller("version")
        prefs.write_text(json.dumps(settings))
        time.sleep(4)
        assert controller("version", "--all").count("Content  1.0.0") == 2
        run(UPDATER, "--root", devices[1], "check", "--from", release)
        wait(lambda: controller("version", "--all").count("Content  1.2.0") == 2, workers)
        assert "Master volume: 0%" in controller("status")
        assert "New bench patch" in controller("list", "sounds")
        print(controller("version", "--all"), flush=True)
        # The signature is valid, but removing a song would break existing devices.
        next((tmp / "data/songs").glob("*.json")).unlink()
        pack(tmp, release, "content", "1.3.0")
        for device in devices:
            try:
                run(UPDATER, "--root", device, "check", "--from", release)
            except RuntimeError as error:
                assert "candidate library check failed" in str(error), error
            else:
                raise AssertionError("accepted a library that removes a song")
        assert controller("version", "--all").count("Content  1.2.0") == 2
        assert "New bench patch" in controller("list", "sounds")
        # curl --fail returns 22 for an HTTP rejection. No real requests.
        (tmp / "api/curl").write_text("#!/bin/sh\nexit 22\n")
        try:
            run(UPDATER, "--root", devices[1], "check",
                env=dict(os.environ, PATH=str(tmp / "api") + os.pathsep + os.environ["PATH"]))
        except RuntimeError as error:
            assert "GitHub download failed" in str(error) and "fixture_token" not in str(error)
        else:
            raise AssertionError("reported success for a rejected GitHub request")
        assert controller("version", "--all").count("Content  1.2.0") == 2
        pack(tmp, release, "software", "1.1.0")
        run(UPDATER, "--root", devices[0], "check", "--from", release)
        controller("end-session")
        for worker in workers:
            assert worker.wait(timeout=10) == 0
        workers.clear()
        workers.append(start(devices[0], "conductor"))
        wait(lambda: "Robin" in controller("version"), workers)
        restarted = controller("version")
        assert "Software 1.0.0" in restarted and "Pending software 1.1.0" in restarted, restarted
        assert "Content  1.2.0" in restarted
        # systemd sends SIGTERM to the supervisor. A fresh process must be
        # able to reclaim the same device lock, listener and audio output.
        workers[0].terminate()
        assert workers[0].wait(timeout=10) == 0
        workers[0] = start(devices[0], "conductor")
        wait(lambda: "Robin" in controller("version"), workers)
        controller("end-session")
        assert workers[0].wait(timeout=10) == 0
    finally:
        for worker in workers:
            if worker.poll() is None:
                worker.terminate()
                worker.wait(timeout=10)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        bench(Path(directory))
