#!/bin/sh
# Build the native server outside the IDE workspace dependency graph.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
exec "${PYTHON:-python3}" - "$root" "$@" <<'PY'
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

try:
    import tomllib
except ModuleNotFoundError:
    sys.exit("Building arkts-lsp requires Python 3.11 or newer to check both Cargo.lock files.")

ROOT = Path(sys.argv[1])
REV = "177d6cc78a15005bae6455f79c33510a61fd5058"
REMOTE = "https://github.com/harmony-contrib/oxk-zed.git"

cli = argparse.ArgumentParser(prog="scripts/build-arkts-lsp.sh",
    description="Build the native ArkTS server and stage it next to the IDE.")
cli.add_argument("--source", type=Path, help="Trusted local oxk-zed checkout (default: pinned upstream revision)")
cli.add_argument("--profile", choices=("dev", "release"), default="dev")
cli.add_argument("--output-dir", type=Path, help="IDE executable directory (default: target/debug or target/release)")
cli.add_argument("--offline", action="store_true", help="Use cached sources and dependencies only")
cli.add_argument("--check-locks", action="store_true", help="Verify the native OXC revision without compiling")
args = cli.parse_args(sys.argv[2:])
target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
build = target / "arkts-lsp"
output = (args.output_dir or target / ("debug" if args.profile == "dev" else "release")).resolve()


def pinned_source():
    # Cargo caches can prune files inside a nested Git checkout. Keep the
    # pinned tree in the runner's per-job directory when packaging in CI.
    cache = Path(os.environ.get("ARKTS_LSP_SOURCE_CACHE", build))
    source = cache / ("oxk-zed-" + REV)
    if not source.exists():
        if args.offline:
            cli.error("Pinned source is not cached. Supply --source PATH or omit --offline.")
        cache.mkdir(parents=True, exist_ok=True)
        with TemporaryDirectory(dir=cache) as temp:
            checkout = Path(temp) / "checkout"
            subprocess.run(["git", "init", "-q", str(checkout)], check=True)
            git = ["git", "-C", str(checkout)]
            subprocess.run(git + ["fetch", "--depth=1", "--no-tags", REMOTE, REV], check=True)
            subprocess.run(git + ["checkout", "-q", "--detach", REV], check=True)
            checkout.rename(source)
    git = ["git", "-C", str(source)]
    head = subprocess.check_output(git + ["rev-parse", "HEAD"], text=True).strip()
    changes = subprocess.check_output(git + ["status", "--porcelain", "--ignored"])
    # Some Cargo distributions always write to the workspace's own target/.
    # Accept only that ignored output, never edits, extra sources or configuration.
    if head != REV or any(line != b"!! target/" for line in changes.splitlines()):
        cli.error("Cached source differs from the pinned revision. Use --source for local changes.")
    return source


def ide_oxc(packages, lock):
    # NSH's bundler also locks a separate crates.io compiler via Rolldown.
    # Follow the IDE's OXC edges by Cargo package ID, including transitive
    # compiler crates. An unqualified edge must still resolve uniquely.
    candidates = {}
    pending = []
    for package in packages:
        name = package["name"]
        if name.startswith("oxc_"):
            versioned = f"{name} {package['version']}"
            for key in (name, versioned, f"{versioned} ({package.get('source', '')})"):
                candidates.setdefault(key, []).append(package)
        elif name.startswith("open-deveco-") and "source" not in package:
            pending.extend(package.get("dependencies", []))

    visited = set()
    while pending:
        edge = pending.pop()
        if not edge.startswith("oxc_") or edge in visited:
            continue
        visited.add(edge)
        matches = candidates.get(edge, [])
        if len(matches) != 1:
            cli.error(f"{lock} cannot uniquely resolve {edge}")
        package, = matches
        yield package
        pending.extend(package.get("dependencies", []))


def check_oxc(source):
    # The IDE pins a rev and oxk-zed tracks a branch. Compare the resolved
    # commits, not branch names or package versions alone.
    revisions = set()
    resolved = {}
    for folder, required in [(ROOT, {"oxc_formatter"}), (source, set())]:
        lock = folder / "Cargo.lock"
        with lock.open("rb") as file:
            packages = tomllib.load(file)["package"]
        if folder == ROOT:
            packages = ide_oxc(packages, lock)
        seen = set()
        for package in packages:
            name = package["name"]
            if not name.startswith("oxc_"):
                continue
            if name in seen:
                cli.error(f"{lock} contains more than one {name}")
            seen.add(name)
            origin, _, commit = package.get("source", "").partition("#")
            # The index and source map crates ship independently of the compiler fork.
            if name in {"oxc_index", "oxc_sourcemap"}:
                if origin != "registry+https://github.com/rust-lang/crates.io-index" or not package.get("checksum"):
                    cli.error(f"{lock} must pin {name} to a crates.io checksum")
                identity = (package["version"], origin, package["checksum"])
            else:
                if origin.split("?")[0] != "git+https://github.com/ohos-rs/oxc" or not commit:
                    cli.error(f"{lock} must use the OHOS OXC fork for {name}")
                revisions.add(commit)
                identity = (package["version"], commit)
            if resolved.setdefault(name, identity) != identity:
                cli.error(f"IDE and oxk-zed disagree on {name}: {resolved[name]} vs {identity}")
        missing = (required | {"oxc_allocator", "oxc_parser", "oxc_span"}) - seen
        if missing:
            cli.error(f"{lock} is missing {sorted(missing)}")
    if len(revisions) != 1:
        cli.error("IDE and oxk-zed must pin the same OXC revision: " + ", ".join(sorted(revisions)))
    print("OHOS OXC:", revisions.pop(), flush=True)


def compile_server(source):
    for required in ("Cargo.toml", "Cargo.lock", "crates/arkts-lsp/Cargo.toml", "LICENSE"):
        if not (source / required).is_file():
            cli.error(f"Missing oxk-zed file: {source / required}")
    cmd = ["cargo", "build", "--locked", "--manifest-path", str(source / "Cargo.toml"),
           "-p", "arkts-lsp", "--bin", "arkts-lsp", "--profile", args.profile,
           "--target-dir", str(build), "--message-format=json-render-diagnostics"]
    if args.profile == "dev":
        # System resource indexing scans large DevEco SDK files on startup.
        # Keep the services crate optimized even in a debug IDE.
        cmd.extend(["--config", "profile.dev.package.arkts-services.opt-level=3"])
    if args.offline:
        cmd.append("--offline")
    # Build from the IDE root to keep Cargo output out of the user's checkout.
    # Cargo reports the actual target triple, executable and dependency roots,
    # including for cached artifacts. Do not guess paths under ~/.cargo.
    result = subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE, check=True)
    roots = {}
    binary = None
    for line in result.stdout.splitlines():
        record = json.loads(line)
        if record.get("reason") != "compiler-artifact":
            continue
        name = record["target"]["name"]
        if name == "arkts-lsp" and record.get("executable"):
            binary = Path(record["executable"])
        elif name in ("oxc_parser", "tsrs_core"):
            roots[name] = Path(record["manifest_path"]).parents[2]
    if not binary or not binary.is_file() or len(roots) != 2:
        cli.error("Missing the native server or OXC/tsrs artifacts in Cargo output.")
    return binary, roots


def install(src, dest, mode):
    # Changing the inode avoids stale macOS executable signatures on rebuild.
    dest.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=dest.parent) as temp:
        staged = Path(temp) / dest.name
        shutil.copyfile(src, staged)
        staged.chmod(mode)
        staged.replace(dest)


try:
    source = args.source.resolve() if args.source else pinned_source()
    check_oxc(source)
    if args.check_locks:
        sys.exit(0)
    binary, roots = compile_server(source)
    resources = output
    if output.name == "MacOS" and output.parent.name == "Contents":
        resources = output.parent / "Resources"
    notices = resources / "arkts-lsp-licenses"
    for project, directory, names in [
        ("oxk-zed", source, ["LICENSE"]),
        ("oxc", roots["oxc_parser"], ["LICENSE", "THIRD-PARTY-LICENSE"]),
        ("tsrs", roots["tsrs_core"], ["LICENSE", "NOTICE"]),
    ]:
        for name in names:
            install(directory / name, notices / project / name, 0o644)
    install(binary, output / binary.name, 0o755)
    print("ArkTS server:", output / binary.name)
    print("License notices:", notices)
except subprocess.CalledProcessError as error:
    sys.exit(error.returncode)
except (OSError, ValueError) as error:
    sys.exit(f"ArkTS server: {error}")
PY
