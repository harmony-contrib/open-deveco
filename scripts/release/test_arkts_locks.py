"""Exercise the package builder's lock check without fetching or building the server."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

from layout import ROOT


@unittest.skipUnless(os.name == "posix", "shell entry point requires POSIX paths")
class ArktsLocks(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.script = root / "scripts/build-arkts-lsp.sh"
        self.script.parent.mkdir()
        shutil.copyfile(ROOT / "scripts/build-arkts-lsp.sh", self.script)
        self.server = root / "server"
        self.server.mkdir()
        self.lock = root / "Cargo.lock"
        fork = 'git+https://github.com/ohos-rs/oxc#abc'
        compiler = ''.join(
            f'[[package]]\nname = "oxc_{name}"\nversion = "2.0.0"\nsource = "{fork}"\n'
            for name in ("allocator", "span", "formatter", "parser")
        ) + 'dependencies = ["oxc_span 2.0.0"]\n'
        (self.server / "Cargo.lock").write_text(compiler)
        self.ide = compiler + """
[[package]]
name = "open-deveco-lsp"
dependencies = ["oxc_allocator", "oxc_formatter", "oxc_parser"]
[[package]]
name = "oxc_span"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
[[package]]
name = "rolldown"
dependencies = ["oxc_span 1.0.0"]
"""

    def check_lock(self, ide):
        self.lock.write_text(ide)
        return subprocess.run(
            ["sh", self.script, "--offline", "--source", self.server, "--check-locks"],
            env=dict(os.environ, PYTHON=sys.executable), capture_output=True, text=True,
        )

    def test_bundler_can_pin_a_separate_compiler(self):
        result = self.check_lock(self.ide)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_independent_crates_io_utility_versions_may_differ(self):
        server_lock = (self.server / "Cargo.lock").read_text() + (
            '\n[[package]]\nname = "oxc_index"\nversion = "5.0.0"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
            'checksum = "191884bee6c3744909a51acc7d78d4ae370d817b25875b10642f632327b6296e"\n'
        )
        (self.server / "Cargo.lock").write_text(server_lock)
        ide_lock = self.ide.replace(
            'dependencies = ["oxc_allocator", "oxc_formatter", "oxc_parser"]',
            'dependencies = ["oxc_allocator", "oxc_formatter", "oxc_index 5.0.1", "oxc_parser"]',
        ) + (
            '\n[[package]]\nname = "oxc_index"\nversion = "5.0.1"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
            'checksum = "c448ca664753487e107221c172cb54ac55b500d6a8d7d126507a837f626c1f26"\n'
        )
        result = self.check_lock(ide_lock)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_compiler_edges_must_unambiguously_pin_the_same_fork(self):
        for edge, error in (("oxc_span", "cannot uniquely resolve"),
                            ("oxc_span 1.0.0", "must use the OHOS OXC fork"),
                            ("oxc_span 3.0.0", "cannot uniquely resolve")):
            with self.subTest(edge=edge):
                result = self.check_lock(self.ide.replace("oxc_span 2.0.0", edge))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(error, result.stderr)
        result = self.check_lock(self.ide.replace("#abc", "#def"))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("disagree", result.stderr)
