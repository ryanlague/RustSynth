"""Installer checks that do not require root, hardware or a running systemd."""
import configparser
import json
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
        self.settings = self.root / ".figurine"
        self.settings.mkdir()
        self.device = self.settings / "device.json"
        self.device.write_text('{"character":"Robin"}')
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

    def test_preflight(self):
        status = {}

        def read(argv, cwd):
            self.assertEqual(argv[:4], ["runuser", "-u", "bandmate", "--"])
            self.assertEqual(cwd, "/")
            if argv[4] == "cat":
                return argv[5].read_bytes()
            return json.dumps(status)

        with patch("install.subprocess.check_output", side_effect=read):
            with self.assertRaisesRegex(ValueError, "Provision"):
                install.preflight("bandmate", self.root)
            status.update(software="1", content="1")
            install.preflight("bandmate", self.root)
            self.device.write_text('{"character":"Robin","input":"terminal"}')
            with self.assertRaisesRegex(ValueError, "button"):
                install.preflight("bandmate", self.root)
            self.device.write_text('{"character":"Robin","input":"button"}')
            (self.settings / "preferences.json").write_text('{"network":"hotspot"}')
            with self.assertRaisesRegex(ValueError, "LAN"):
                install.preflight("bandmate", self.root)
