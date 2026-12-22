"""Exercise staging on every host, even where a particular installer tool is absent."""
import hashlib
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import xml.etree.ElementTree as ET

from checksums import manifest
from layout import FORMATS, ROOT, artifact, stage, version
from windows import installer_xml
from linux import desktop_entry


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        tag = patch.dict(os.environ, RELEASE_TAG="v1.2.3-rc.4")
        tag.start()
        self.addCleanup(tag.stop)
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def inputs(self, ext):
        source = self.root / "release"
        source.mkdir(exist_ok=True)
        for name in ("open-deveco", "arkts-lsp"):
            (source / (name + ext)).write_bytes(b"binary")
        for name in ["oxk-zed/LICENSE", "oxc/LICENSE", "oxc/THIRD-PARTY-LICENSE",
                     "tsrs/LICENSE", "tsrs/NOTICE"]:
            notice = source / "arkts-lsp-licenses" / name
            notice.parent.mkdir(parents=True, exist_ok=True)
            notice.write_bytes(b"notice")
        return source

    def test_required_payload_is_present_on_every_platform(self):
        for host in FORMATS:
            with self.subTest(host=host):
                ext = ".exe" if host.startswith("windows") else ""
                path = self.root / host
                binaries = stage(self.inputs(ext), path, host)
                resources = path / "Contents/Resources" if host.startswith("macos") else path
                for name in ("open-deveco", "arkts-lsp"):
                    self.assertTrue((binaries / (name + ext)).is_file())
                for name in ("LICENSE", "README.md", "locales/en.yaml", "locales/ru.yaml",
                             "locales/zh-CN.yaml", "locales/zh-TW.yaml"):
                    self.assertEqual((ROOT / name).read_bytes(), (resources / name).read_bytes())
                self.assertTrue((resources / "licenses/arkts-queries/LICENSE").is_file())
                self.assertTrue((resources / "arkts-lsp-licenses/tsrs/NOTICE").is_file())

    def test_missing_license_blocks_packaging(self):
        source = self.inputs("")
        (source / "arkts-lsp-licenses/oxc/LICENSE").unlink()
        with self.assertRaises(FileNotFoundError):
            stage(source, self.root / "App", "linux-x86_64")

    def test_installer_uses_every_staged_file_once(self):
        directory = stage(self.inputs(".exe"), self.root / "app & resources", "windows-x86_64")
        doc = ET.fromstring(ET.tostring(installer_xml(directory).getroot()))
        expected = sorted(str(f) for f in directory.rglob("*") if f.is_file())
        self.assertEqual(sorted(n.attrib["Source"] for n in doc.findall(".//{*}File")), expected)
        self.assertEqual(doc.find("{*}Product").attrib["Version"], "1.2.3")
        self.assertEqual(len(doc.findall(".//{*}Shortcut")), 1)
        self.assertEqual(len(doc.findall(".//{*}ComponentRef")), len(expected))

        associations = doc.findall(".//{*}RegistryValue")
        self.assertEqual(len([v for v in associations if v.get("Name") == "OpenDevEco.Source"]), 5)
        self.assertTrue(any(v.get("Value", "").endswith(']" "%1"') for v in associations))

    def test_linux_accepts_multiple_file_arguments(self):
        desktop_entry(self.root, "open-deveco")
        entry = (self.root / "open-deveco.desktop").read_text(encoding="utf-8")
        self.assertIn("Exec=open-deveco %F\n", entry)
        self.assertIn("MimeType=text/x-arkts;", entry)

    def test_checksums_require_the_complete_set(self):
        for target, extensions in FORMATS.items():
            for extension in extensions:
                (self.root / artifact(target, extension)).write_bytes(b"sample")
        manifest(self.root)
        checksum = self.root / "SHA256SUMS.txt"
        lines = checksum.read_text().splitlines()
        self.assertEqual(len(lines), 9)
        digest = hashlib.sha256(b"sample").hexdigest()
        self.assertTrue(all(line.startswith(digest + "  Open-DevEco-v1.2.3-rc.4-") for line in lines))
        path = self.root / artifact("macos-x86_64", "dmg")
        path.write_bytes(b"")
        with self.assertRaises(ValueError):
            manifest(self.root)
        path.unlink()
        with self.assertRaises(ValueError):
            manifest(self.root)
        path.write_bytes(b"sample")
        (self.root / "unrelated.zip").touch()
        with self.assertRaises(ValueError):
            manifest(self.root)

    def test_pr_excludes_only_intel_mac_packages(self):
        for target, extensions in FORMATS.items():
            if target != "macos-x86_64":
                for extension in extensions:
                    (self.root / artifact(target, extension)).write_bytes(b"sample")
        manifest(self.root, pull_request=True)
        self.assertEqual(len((self.root / "SHA256SUMS.txt").read_text().splitlines()), 7)
        with self.assertRaises(ValueError):
            manifest(self.root)
        (self.root / artifact("macos-arm64", "dmg")).unlink()
        with self.assertRaises(ValueError):
            manifest(self.root, pull_request=True)

    def test_reject_non_version_tags(self):
        for tag in ("v1.0.0/invalid", "v1.2", "v1.0.0;exit", "v1.0.0\n"):
            with patch.dict(os.environ, RELEASE_TAG=tag), self.assertRaises(ValueError):
                version()
