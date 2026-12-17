#!/bin/sh
# Stage and verify the local ad hoc app bundle. No notarization or publishing.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
exec python3 - "$root" "$@" <<'PY'
import argparse
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

root = Path(sys.argv[1])
cli = argparse.ArgumentParser(prog="scripts/package-macos.sh",
    description="Package Open-DevEco and the native ArkTS server for this Mac.")
cli.add_argument("--source", type=Path, help="Local oxk-zed checkout (default: pinned upstream revision)")
cli.add_argument("--out", type=Path, default=root / ".nsh" / "out", help="Output directory for the .app")
cli.add_argument("--offline", action="store_true", help="Use the cached ArkTS source and Cargo dependencies")
args = cli.parse_args(sys.argv[2:])
if sys.platform != "darwin":
    cli.error("macOS packaging requires macOS, nsh and codesign.")

out = args.out.resolve()
env = dict(os.environ, CARGO_BUILD_JOBS="1")
if args.offline:
    env["CARGO_NET_OFFLINE"] = "true"


def run(*command):
    subprocess.run(command, cwd=root, env=env, check=True)


try:
    desktop = root / "crates" / "desktop"
    config = json.loads((desktop / "nsh.json").read_text(encoding="utf-8"))
    name = config["name"] + ".app"
    if Path(name).name != name:
        cli.error("Invalid app name in nsh.json")
    out.mkdir(parents=True, exist_ok=True)
    destination = out / name
    if destination.is_symlink():
        cli.error(f"Refusing to replace a symlink: {destination}")
    if destination.exists():
        with (destination / "Contents" / "Info.plist").open("rb") as plist:
            if plistlib.load(plist).get("CFBundleIdentifier") != config["id"]:
                cli.error(f"An unrelated bundle already exists at {destination}")

    # NSH recreates its output. Keep the previous bundle usable until both
    # builds and signature checks have succeeded on the staging filesystem.
    with TemporaryDirectory(prefix=".package-", dir=out) as staging:
        stage = Path(staging)
        # NSH 0.10 only signs on request. Preserve the host's entitlements
        # when we re-sign the bundle after adding the language server.
        run("nsh", "package", desktop, "--target", "macos", "--sign", "-", "--out", stage)
        app = stage / name
        macos = app / "Contents" / "MacOS"
        if not macos.is_dir():
            cli.error(f"NSH did not produce {macos}")
        build = [root / "scripts" / "build-arkts-lsp.sh", "--profile", "release", "--output-dir", macos]
        if args.source:
            build.extend(["--source", args.source.resolve()])
        if args.offline:
            build.append("--offline")
        run(*build)

        notices = macos.parent / "Resources" / "licenses" / "arkts-queries"
        notices.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(root / "crates/syntax/queries/arkts/LICENSE", notices / "LICENSE")
        server = macos / "arkts-lsp"
        sign = ["codesign", "--force", "--sign", "-", "--timestamp=none"]
        run(*sign, server)
        run(*sign, "--preserve-metadata=entitlements", app)
        run("codesign", "--verify", "--deep", "--strict", app)
        run(server, "--version")

        # Do not put the old bundle inside the disposable staging directory
        # until the replacement succeeds, even if rollback itself fails.
        previous = out / (stage.name + "-previous.app")
        if destination.exists():
            destination.rename(previous)
        try:
            app.rename(destination)
        except BaseException:
            if previous.exists() and not destination.exists():
                previous.rename(destination)
            raise
        if previous.exists():
            previous.rename(stage / "previous.app")
    print("Packaged:", destination)
except subprocess.CalledProcessError as error:
    sys.exit(error.returncode)
except (OSError, ValueError, plistlib.InvalidFileException) as error:
    sys.exit(f"macOS package: {error}")
PY
