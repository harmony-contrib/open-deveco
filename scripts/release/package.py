"""Package native binaries on their target OS, then smoke-test the staged host."""
import os
import platform
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from layout import DIST, FORMATS, ROOT, version


def main():
    if sys.platform == "darwin":
        from macos import package
        target = "macos-" + platform.machine().lower()
    elif sys.platform == "win32":
        from windows import package
        target = "windows-" + {"AMD64": "x86_64"}.get(platform.machine(), platform.machine())
    elif sys.platform == "linux":
        from linux import package
        target = "linux-" + platform.machine()
    else:
        raise SystemExit(f"Unsupported host {sys.platform}")
    if target not in FORMATS:
        raise SystemExit(f"Unsupported platform {target}")
    source = Path(os.getenv("CARGO_TARGET_DIR", ROOT / "target")).resolve() / "release"
    print("Packaging", target, version(), flush=True)
    DIST.mkdir(exist_ok=True)
    with TemporaryDirectory() as scratch:
        package(source, Path(scratch), target)


if __name__ == "__main__":
    main()
