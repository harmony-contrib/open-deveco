"""Shared desktop release layout. Inputs are native Cargo and arkts-lsp outputs."""
from pathlib import Path
import json
import os
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]
DESKTOP = ROOT / "crates/desktop"
CONFIG = json.loads((DESKTOP / "nsh.json").read_text(encoding="utf-8"))
NAME = CONFIG["name"]
DIST = ROOT / "dist"
FORMATS = {
    "macos-arm64": ("app.zip", "dmg"),
    "macos-x86_64": ("app.zip", "dmg"),
    "windows-x86_64": ("zip", "msi"),
    "linux-x86_64": ("tar.gz", "deb", "AppImage"),
}


def version():
    tag = os.environ.get("RELEASE_TAG") or "v" + CONFIG["version"]
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9]+(?:[.-][A-Za-z0-9]+)*)?", tag):
        raise ValueError(f"Expected a version tag such as v1.2.3 or v1.2.3-rc.1, got {tag!r}")
    return tag[1:]


def artifact(platform, suffix):
    if suffix not in FORMATS[platform]:
        raise ValueError(f"Unsupported package format {platform}/{suffix}")
    return f"{NAME}-v{version()}-{platform}.{suffix}"


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def stage(source, directory, platform):
    mac = platform.startswith("macos-")
    exe = ".exe" if platform.startswith("windows-") else ""
    binaries = directory / "Contents/MacOS" if mac else directory
    resources = directory / "Contents/Resources" if mac else directory
    binaries.mkdir(parents=True, exist_ok=True)
    resources.mkdir(parents=True, exist_ok=True)
    for name in ("open-deveco", "arkts-lsp"):
        output = binaries / (name + exe)
        shutil.copyfile(source / output.name, output)
        output.chmod(0o755)
    for name in ("README.md", "LICENSE"):
        shutil.copyfile(ROOT / name, resources / name)
    shutil.copytree(ROOT / "locales", resources / "locales")
    notices = resources / "licenses/arkts-queries"
    notices.mkdir(parents=True)
    shutil.copyfile(ROOT / "crates/syntax/queries/arkts/LICENSE", notices / "LICENSE")
    for notice in ("oxk-zed/LICENSE", "oxc/LICENSE", "oxc/THIRD-PARTY-LICENSE",
                   "tsrs/LICENSE", "tsrs/NOTICE"):
        path = Path("arkts-lsp-licenses") / notice
        (resources / path).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / path, resources / path)
    return binaries


def smoke(directory):
    ext = ".exe" if os.name == "nt" else ""
    run(directory / ("open-deveco" + ext), "--headless", cwd=directory, timeout=90)
    run(directory / ("arkts-lsp" + ext), "--version", cwd=directory, timeout=30)
