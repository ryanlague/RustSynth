"""Installer checks that do not require root, hardware or a running systemd."""
import configparser
import subprocess
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import install


class InstallerTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        accounts = patch("install.pwd.getpwnam")
        self.account = accounts.start().return_value
        self.account.pw_uid = 1001
        self.addCleanup(accounts.stop)

    def test_unit(self):
        unit = configparser.ConfigParser(interpolation=None)
        unit.read_string(install.render("bandmate", self.root))
        service = unit["Service"]
        self.assertEqual(service["User"], "bandmate")
        self.assertEqual(service["WorkingDirectory"], str(self.root))
        self.assertEqual(service["ExecStart"], f"{self.root}/updater --root {self.root} run")
        self.assertEqual(service["StandardInput"], "null")
        self.assertEqual(service["Restart"], "on-failure")
        self.assertEqual(unit["Install"]["WantedBy"], "multi-user.target")

    def test_rejects_unsafe_unit_values(self):
        for path in ("/", "relative", "/a b", "/%i", "/a\nUser=root", "/$HOME"):
            with self.subTest(path=path), self.assertRaises(ValueError):
                install.render("bandmate", Path(path))
        with self.assertRaises(ValueError):
            install.render("bad\nname", self.root)
        self.account.pw_uid = 0
        with self.assertRaises(ValueError):
            install.render("root", self.root)

    @patch("install.subprocess.run")
    def test_preflight_uses_the_service_account(self, run):
        install.preflight("bandmate", self.root)
        for command in run.call_args_list:
            self.assertEqual(command.args[0][:4], ["runuser", "-u", "bandmate", "--"])
            self.assertTrue(command.kwargs["check"])
        self.assertEqual(run.call_args.args[0][4:],
                         [self.root / "updater", "--root", self.root, "verify-service"])

    @patch("install.subprocess.run")
    def test_invalid_installation_never_enables_the_unit(self, run):
        run.side_effect = [None, None, subprocess.CalledProcessError(1, "verify-service")]
        with patch("install.os.geteuid", return_value=0), \
                patch("install.Path.is_dir", return_value=True), \
                patch("install.SYSTEM", self.root):
            with self.assertRaises(subprocess.CalledProcessError):
                install.install("bandmate", self.root)
        self.assertFalse((self.root / install.UNIT).exists())
        self.assertEqual(run.call_count, 3)
