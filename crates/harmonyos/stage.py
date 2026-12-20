"""Stage an ARM64 HarmonyOS project from the locked NSH runtime and our ArkTS host."""
import argparse
import json
from pathlib import Path
import re
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
ABI = "arm64-v8a"
LIBRARY = "libnsh_platform_harmonyos.so"


def inputs():
    result = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked",
         "--filter-platform", "aarch64-unknown-linux-ohos"],
        cwd=ROOT, check=True, capture_output=True,
    )
    packages = json.loads(result.stdout)["packages"]
    runtime, = [p for p in packages if p["name"] == "nsh-platform-harmonyos"]
    host, = [p for p in packages if p["name"] == "open-deveco-harmonyos"]
    return Path(runtime["manifest_path"]).parent, host["version"]


def substitutions(version):
    ability = {
        "name": "EntryAbility",
        "srcEntry": "./ets/entryability/EntryAbility.ets",
        "icon": "$media:app_icon",
        "label": "$string:app_name",
        "startWindowIcon": "$media:app_icon",
        "startWindowBackground": "$color:start_window_background",
        "exported": True,
        "skills": [{"entities": ["entity.system.home"], "actions": ["action.system.home"]}],
    }
    return {
        "appName": "Open-DevEco",
        "appIcon": "$media:app_icon",
        "vendor": "harmony-contrib",
        "bundleName": "org.harmonycontrib.opendeveco",
        "versionName": version,
        "versionCode": "1000000",
        "productSigning": "",
        "signingConfigs": "[]",
        "sdkVersions": '"compatibleSdkVersion": "6.1.0(23)", "targetSdkVersion": "6.1.0(23)",',
        "runtimeOS": "HarmonyOS",
        "extraModules": "",
        "requestPermissions": '[{"name":"ohos.permission.INTERNET"}]',
        "abilities": json.dumps([ability]),
        "moduleExtras": "",
        "startWindowBackground": "#F5F5F5",
        "entryBuildOption": "{}",
        "entryDependencies": json.dumps({
            "@nsh/harmonyos": "file:../nsh",
            LIBRARY: "file:../nsh/src/main/cpp/types/libnsh_platform_harmonyos",
        }),
    }


def prepare(output, library):
    if library:
        with library.open("rb") as source:
            header = source.read(20)
        if header[:6] != b"\x7fELF\x02\x01" or header[16:20] != b"\x03\x00\xb7\x00":
            raise ValueError("Expected an AArch64 ELF shared library")
    runtime, version = inputs()
    values = substitutions(version)
    output.mkdir(parents=True, exist_ok=False)
    shutil.copytree(runtime / "arkts", output / "nsh")
    shutil.copyfile(runtime / "LICENSE", output / "nsh/LICENSE")
    shutil.copyfile(ROOT / "LICENSE", output / "LICENSE")
    template = runtime / "template"
    for file in template.rglob("*"):
        if not file.is_file():
            continue
        name = file.relative_to(template)
        if name.as_posix() == "entry/src/main/resources/base/element/string.json":
            continue  # This host has no permission prompts.
        target = output / name
        target.parent.mkdir(parents=True, exist_ok=True)
        if file.suffix == ".ets":
            shutil.copyfile(HERE / "template" / file.name, target)
        elif file.suffix in (".json", ".json5"):
            content = re.sub(r"\{\{(\w+)\}\}", lambda m: values[m[1]],
                             file.read_text(encoding="utf-8"))
            target.write_text(content, encoding="utf-8")
        elif file.name == "app_icon.svg":
            shutil.copyfile(ROOT / "assets/icon.svg", target)
        else:
            shutil.copyfile(file, target)
    if library:
        destination = output / "entry/libs" / ABI
        destination.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(library, destination / LIBRARY)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="New destination directory")
    parser.add_argument("--library", type=Path, help="Include the ohpm-rs ARM64 library")
    args = parser.parse_args()
    prepare(args.output, args.library)
