#!/usr/bin/env python3
"""Reproducible 120 FPS workbench acceptance harness.

The script generates a deterministic large project, launches the desktop host
built with the ``perf-trace`` feature, guides a fixed-duration interaction
scenario, and hands the raw trace to ``open-deveco --perf-report``.  It never
invents frame metrics: when the host display is not a 120 Hz panel or when the
binary lacks ``--features perf-trace`` it reports that boundary instead.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
EDITOR_REL = "entry/src/main/ets/pages/EditorLarge.ets"
REFRESH_REL = "entry/src/main/ets/pages/RefreshTarget.ets"

# The scenario has fixed names and durations. Phases named idle* are checked
# for zero presented frames by the report.
PHASES = (
    ("idle-before", 2, "Hands off. Keep the Open-DevEco window visible and focused."),
    ("editor-scroll", 6, "Continuously scroll the large editor file."),
    ("tree-scroll", 6, "Continuously scroll the project tree."),
    ("splitter-drag", 6, "Continuously drag a workspace splitter."),
    (
        "discrete-input",
        4,
        "Click inside EditorLarge.ets, type single characters with pauses and backspace them; then click a project-tree folder row. Leave no text input focused.",
    ),
    (
        "editor-scroll-file-change",
        8,
        f"Continuously scroll the editor; the harness rewrites {REFRESH_REL} every 250 ms.",
    ),
    (
        "search-files",
        8,
        "Open Search Everywhere (Cmd/Ctrl+P -> Files), type/backspace a query and scroll results; let the last query settle.",
    ),
    (
        "search-close",
        1,
        "Press Escape to close Search Everywhere so the idle check starts without a focused input caret.",
    ),
    ("idle-after", 2, "Hands off."),
)


def default_app() -> Path:
    name = "open-deveco.exe" if os.name == "nt" else "open-deveco"
    return Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve() / "release" / name


def write_json5(path: Path, value: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def generate_fixture(target: Path, files: int, lines: int) -> None:
    target.mkdir(parents=True, exist_ok=True)
    write_json5(
        target / "oh-package.json5",
        {"name": "perf-fixture", "version": "1.0.0", "description": "", "dependencies": {}},
    )
    write_json5(
        target / "build-profile.json5",
        {
            "app": {"products": [{"name": "default"}]},
            "modules": [{"name": "entry", "srcPath": "./entry"}],
        },
    )
    write_json5(
        target / "AppScope" / "app.json5",
        {
            "app": {
                "bundleName": "com.example.perffixture",
                "vendor": "example",
                "versionCode": 1000000,
                "versionName": "1.0.0",
            }
        },
    )
    write_json5(target / "entry" / "build-profile.json5", {"apiType": "stageMode"})
    write_json5(
        target / "entry" / "src" / "main" / "module.json5",
        {
            "module": {
                "name": "entry",
                "type": "entry",
                "description": "$string:module_desc",
                "mainElement": "EntryAbility",
                "deviceTypes": ["phone"],
                "deliveryWithInstall": True,
                "installationFree": False,
                "pages": "$profile:main_pages",
                "abilities": [],
            }
        },
    )
    write_json5(
        target / "entry" / "src" / "main" / "resources" / "base" / "element" / "string.json",
        {"string": [{"name": "module_desc", "value": "Open-DevEco performance fixture"}]},
    )
    write_json5(
        target / "entry" / "src" / "main" / "resources" / "base" / "profile" / "main_pages.json",
        {"src": ["pages/EditorLarge"]},
    )

    editor = target / EDITOR_REL
    editor.parent.mkdir(parents=True, exist_ok=True)
    editor.write_text(
        "\n".join(f"const value_{index:05}: number = {index};" for index in range(lines)) + "\n",
        encoding="utf-8",
    )
    refresh = target / REFRESH_REL
    refresh.write_text("export const refreshTarget: number = 0;\n", encoding="utf-8")

    base = target / "entry" / "src" / "main" / "ets"
    written = 0
    for index in range(files):
        directory = base / f"feature{index // 100:04d}" / "pages"
        directory.mkdir(parents=True, exist_ok=True)
        body = (
            f"export class CartItem{index:06d} {{\n"
            f"  readonly id: number = {index};\n"
            "  get label(): string {\n"
            f"    return 'cart item {index}';\n"
            "  }\n"
            "}\n"
        )
        (directory / f"CartItem{index:06d}.ets").write_text(body, encoding="utf-8")
        written += 1

    print(f"Fixture: {target}", flush=True)
    print(f"  tree/search files: {written} (+ editor and refresh targets)", flush=True)
    print(f"  editor: {editor} ({lines} lines)", flush=True)
    print(f"  watcher target: {refresh}", flush=True)


def read_trace_progress(trace: Path) -> tuple[dict, bool]:
    meta = {}
    saw_frame = False
    try:
        text = trace.read_text(encoding="utf-8", errors="replace")
    except FileNotFoundError:
        return meta, False
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            event = json.loads(line)
        except json.JSONDecodeError:
            continue
        if not isinstance(event, dict):
            continue
        if event.get("kind") == "meta":
            meta = event
        elif event.get("kind") == "frame":
            saw_frame = True
    return meta, saw_frame


def wait_for_capture(app: Path, proc: subprocess.Popen, trace: Path, timeout: float) -> dict:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise SystemExit(
                f"Open-DevEco exited before producing a frame trace (code {proc.returncode})."
            )
        meta, saw_frame = read_trace_progress(trace)
        if saw_frame:
            return meta
        time.sleep(0.2)
    raise SystemExit(
        f"No presented frame appeared in {trace} within {timeout:.0f}s.\n"
        f"Build the capture host with:\n"
        f"  cargo build --release -p open-deveco-desktop --features perf-trace\n"
        f"and pass its binary with --app."
    )


def print_capture_meta(meta: dict) -> None:
    if not meta:
        print("Capture metadata: missing (no meta record yet)")
        return
    print(
        "Capture: "
        f"{meta.get('os', '?')} {meta.get('arch', '?')} | "
        f"window {meta.get('window_width_px', 0):.0f}x{meta.get('window_height_px', 0):.0f}px "
        f"scale {meta.get('scale_factor', 0):.2f} active={meta.get('window_active')} | "
        f"power={meta.get('power_mode', '?')} thermal={meta.get('thermal_state', '?')}"
    )
    refresh_ns = meta.get("display_refresh_ns")
    if refresh_ns:
        hz = 1_000_000_000.0 / refresh_ns
        print(f"Display refresh reported by platform: {hz:.3f} Hz ({refresh_ns} ns)")
        if hz < 119.0:
            print(
                "WARNING: this display is not 120 Hz; 120 FPS acceptance remains unverified "
                "on this machine even though the other metrics are valid."
            )
    else:
        print(
            "WARNING: the platform did not report a display refresh interval; "
            "pass --refresh-ns or --refresh-hz to --perf-report only with a measured period."
        )


def run_report(app: Path, trace: Path, phases: Path | None, extra: list[str]) -> int:
    command = [str(app), "--perf-report", str(trace)]
    if phases is not None:
        command += ["--phases", str(phases)]
    command += extra
    print("\nReport command:", " ".join(command), flush=True)
    return subprocess.run(command).returncode


def command_fixture(args: argparse.Namespace) -> int:
    generate_fixture(Path(args.directory).resolve(), args.files, args.lines)
    return 0


def command_launch(args: argparse.Namespace) -> int:
    app = Path(args.app).resolve() if args.app else default_app()
    project = Path(args.project).resolve()
    if not app.is_file():
        raise SystemExit(
            f"Missing Release host {app}\n"
            "Build the capture host with:\n"
            "  cargo build --release -p open-deveco-desktop --features perf-trace"
        )
    if not project.is_dir():
        raise SystemExit(f"Project directory does not exist: {project}")
    trace = Path(args.trace).resolve()
    phases_path = Path(args.phases).resolve()
    trace.parent.mkdir(parents=True, exist_ok=True)
    phases_path.parent.mkdir(parents=True, exist_ok=True)
    for stale in (trace, phases_path):
        try:
            stale.unlink()
        except FileNotFoundError:
            pass

    env = os.environ.copy()
    env["OPEN_DEVECO_FRAME_TRACE"] = str(trace)
    env["NSH_FPS"] = "1"
    editor = project / EDITOR_REL
    command = [str(app), str(project)]
    if editor.is_file():
        command.append(str(editor))

    print("Launching:", " ".join(command), flush=True)
    print(f"Trace: {trace}\nPhases: {phases_path}", flush=True)
    proc = subprocess.Popen(command, env=env)
    phases = []
    try:
        meta = wait_for_capture(app, proc, trace, args.timeout)
        print_capture_meta(meta)
        print(
            "\nAcceptance requires a Release build on a 120 Hz display with the window visible "
            "and focused.",
            flush=True,
        )
        if args.warmup > 0:
            print(
                f"\nWarm-up {args.warmup}s: trust the fixture project if prompted, dismiss any "
                "sync error, and make sure EditorLarge.ets is open.",
                flush=True,
            )
            time.sleep(args.warmup)
        else:
            print(
                "\nIf the trust prompt appears, trust the fixture project before continuing.",
                flush=True,
            )

        refresh_path = project / REFRESH_REL
        for name, seconds, instruction in PHASES:
            print(f"\n[{name}] {seconds}s: {instruction}", flush=True)
            start_ms = int(time.time() * 1000)
            deadline = time.monotonic() + seconds
            if name == "editor-scroll-file-change" and refresh_path.is_file():
                counter = 0
                while time.monotonic() < deadline:
                    refresh_path.write_text(
                        f"export const refreshTarget: number = {counter};\n", encoding="utf-8"
                    )
                    counter += 1
                    time.sleep(min(0.25, max(0.0, deadline - time.monotonic())))
            else:
                time.sleep(seconds)
            end_ms = int(time.time() * 1000)
            phases.append({"name": name, "start_epoch_ms": start_ms, "end_epoch_ms": end_ms})
            print(f"[{name}] complete", flush=True)
    except KeyboardInterrupt:
        print("\nInterrupted; keeping completed phases.", flush=True)
    finally:
        phases_path.write_text(json.dumps(phases, indent=2) + "\n", encoding="utf-8")
        # Give the writer thread time to flush the last batch before stopping.
        time.sleep(0.5)
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)

    if args.no_report:
        return 0
    if not phases:
        print("No completed phases; skipping report.", file=sys.stderr)
        return 1
    extra = []
    if args.refresh_ns:
        extra += ["--refresh-ns", str(args.refresh_ns)]
    if args.refresh_hz:
        extra += ["--refresh-hz", str(args.refresh_hz)]
    if args.json:
        extra.append("--json")
    return run_report(app, trace, phases_path, extra)


def command_report(args: argparse.Namespace) -> int:
    app = Path(args.app).resolve() if args.app else default_app()
    if not app.is_file():
        raise SystemExit(f"Missing host binary {app}")
    trace = Path(args.trace).resolve()
    phases = Path(args.phases).resolve() if args.phases else None
    extra = []
    if args.refresh_ns:
        extra += ["--refresh-ns", str(args.refresh_ns)]
    if args.refresh_hz:
        extra += ["--refresh-hz", str(args.refresh_hz)]
    if args.json:
        extra.append("--json")
    return run_report(app, trace, phases, extra)


def main() -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    sub = parser.add_subparsers(dest="command", required=True)

    fixture = sub.add_parser("fixture", help="Generate a deterministic large project")
    fixture.add_argument("directory", help="Destination directory (outside the repository)")
    fixture.add_argument("--files", type=int, default=2000, help="Generated tree/search files")
    fixture.add_argument("--lines", type=int, default=5000, help="Lines in EditorLarge.ets")
    fixture.set_defaults(func=command_fixture)

    launch = sub.add_parser("launch", help="Run the fixed-duration guided capture scenario")
    launch.add_argument("--app", help="Release binary built with --features perf-trace")
    launch.add_argument("--project", required=True, help="Fixture project directory")
    launch.add_argument(
        "--trace",
        default=str(Path(tempfile.gettempdir()) / "open-deveco-frame-trace.jsonl"),
        help="Raw JSONL trace path",
    )
    launch.add_argument(
        "--phases",
        default=str(Path(tempfile.gettempdir()) / "open-deveco-perf-phases.json"),
        help="Phase boundary JSON path",
    )
    launch.add_argument("--warmup", type=float, default=8.0, help="Warm-up seconds before phases")
    launch.add_argument("--timeout", type=float, default=60.0, help="Seconds to wait for first frame")
    launch.add_argument("--refresh-ns", type=int, help="Exact fallback refresh period in nanoseconds")
    launch.add_argument("--refresh-hz", type=float, help="Fallback refresh rate when platform omits it")
    launch.add_argument("--json", action="store_true", help="Print the report as JSON")
    launch.add_argument("--no-report", action="store_true", help="Capture only; report later")
    launch.set_defaults(func=command_launch)

    report = sub.add_parser("report", help="Analyze an existing trace")
    report.add_argument("trace", help="Trace JSONL file")
    report.add_argument("--phases", help="Phase boundary JSON file")
    report.add_argument("--app", help="Host binary exposing --perf-report")
    report.add_argument("--refresh-ns", type=int, help="Exact fallback refresh period in nanoseconds")
    report.add_argument("--refresh-hz", type=float, help="Fallback refresh rate when platform omits it")
    report.add_argument("--json", action="store_true", help="Print the report as JSON")
    report.set_defaults(func=command_report)

    args = parser.parse_args()
    return int(args.func(args))


if __name__ == "__main__":
    sys.exit(main())
