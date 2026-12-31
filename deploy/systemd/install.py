#!/usr/bin/env python3
"""Install a provisioned figurine as a system service on Linux."""
import argparse
import os
from pathlib import Path
import pwd
import re
import subprocess
import tempfile

UNIT = "bandmates.service"
TEMPLATE = Path(__file__).with_name(UNIT + ".in")
SYSTEM = Path("/etc/systemd/system")


def render(user, root):
    # These values go directly into systemd directives, including ExecStart.
    if not re.fullmatch(r"[a-zA-Z_][a-zA-Z0-9_-]*", user) or pwd.getpwnam(user).pw_uid == 0:
        raise ValueError("Choose a non-root service account")
    if root == Path("/") or not re.fullmatch(r"/[a-zA-Z0-9_./-]+", str(root)):
        raise ValueError("Use a dedicated absolute path without spaces or special characters")
    return TEMPLATE.read_text().replace("@USER@", user).replace("@ROOT@", str(root))


def preflight(user, root):
    # Use the same signed application and configuration parser as startup.
    def check(*args):
        subprocess.run(["runuser", "-u", user, "--", *args], cwd="/", check=True)

    check("test", "-w", root)
    check("test", "-w", root / ".figurine")
    check(root / "updater", "--root", root, "verify-service")


def install(user, root):
    unit = render(user, root)
    if os.geteuid() != 0 or not Path("/run/systemd/system").is_dir():
        raise ValueError("Run with sudo on a Linux system booted with systemd")
    target = SYSTEM / UNIT
    if target.is_symlink() or (target.exists() and target.read_text() != unit):
        raise ValueError(f"Review and move the existing {target} before replacing it")
    preflight(user, root)
    if not target.exists():
        with tempfile.TemporaryDirectory(dir=SYSTEM) as tmp:
            candidate = Path(tmp) / UNIT
            candidate.write_text(unit)
            candidate.chmod(0o644)
            subprocess.run(["systemd-analyze", "verify", candidate], check=True)
            candidate.replace(target)
    subprocess.run(["systemctl", "daemon-reload"], check=True)
    subprocess.run(["systemctl", "enable", "--now", UNIT], check=True)
    print("Enabled bandmates.service. Check startup with journalctl -u bandmates -b")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("user", help="non-root Linux account that owns the installation")
    parser.add_argument("root", type=Path, help="provisioned directory containing updater")
    args = parser.parse_args()
    try:
        install(args.user, args.root.resolve(strict=True))
    except (KeyError, ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.error(str(error))
