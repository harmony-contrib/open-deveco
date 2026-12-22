"""Build a portable archive, Debian package and self-contained AppDir."""
import os
from pathlib import Path
import shutil
import tarfile

from layout import CONFIG, DESKTOP, DIST, NAME, artifact, run, smoke, stage, version


def desktop_entry(directory, command):
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "open-deveco.desktop").write_text(
        f"[Desktop Entry]\nType=Application\nName={NAME}\nExec={command} %F\n"
        "MimeType=text/x-arkts;text/typescript;text/javascript;application/javascript;application/json;application/json5;text/plain;inode/directory;\n"
        "Icon=open-deveco\nTerminal=false\nCategories=Development;IDE;\n",
        encoding="utf-8",
    )


def package(source, scratch, target):
    appdir = scratch / "Open-DevEco.AppDir"
    app = stage(source, appdir / "usr/lib/open-deveco", target)
    smoke(app)
    with tarfile.open(DIST / artifact(target, "tar.gz"), "w:gz") as archive:
        archive.add(app, arcname=NAME)

    icon = DESKTOP / CONFIG["icon"]["linux"]
    share = appdir / "usr/share"
    icons = share / "icons/hicolor/1024x1024/apps"
    icons.mkdir(parents=True)
    shutil.copyfile(icon, icons / "open-deveco.png")
    desktop_entry(share / "applications", "open-deveco")
    mime = share / "mime/packages"
    mime.mkdir(parents=True)
    (mime / "open-deveco.xml").write_text(
        '<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">'
        '<mime-type type="text/x-arkts"><comment>ArkTS source</comment>'
        '<sub-class-of type="text/plain"/><glob pattern="*.ets"/>'
        '</mime-type></mime-info>\n', encoding="utf-8",
    )
    commands = appdir / "usr/bin"
    commands.mkdir()
    (commands / "open-deveco").symlink_to("../lib/open-deveco/open-deveco")

    control = appdir / "DEBIAN"
    control.mkdir(mode=0o755)
    (control / "control").write_text(
        f"Package: open-deveco\nVersion: {version().replace('-', '~', 1)}\n"
        "Architecture: amd64\nSection: devel\nPriority: optional\n"
        "Maintainer: Open-DevEco contributors <harmony-contrib@users.noreply.github.com>\n"
        "Homepage: https://github.com/harmony-contrib/open-deveco\n"
        "Depends: libc6, libstdc++6, libfontconfig1, libx11-6, libxcb1, libwayland-client0, "
        "libxkbcommon0, libxkbcommon-x11-0, libvulkan1\n"
        "Description: Open-DevEco desktop IDE for OpenHarmony and HarmonyOS\n",
        encoding="utf-8",
    )
    deb = DIST / artifact(target, "deb")
    run("dpkg-deb", "--root-owner-group", "--build", appdir, deb)
    run("dpkg-deb", "--extract", deb, scratch / "deb")
    smoke(scratch / "deb/usr/lib/open-deveco")
    shutil.rmtree(control)

    desktop_entry(appdir, "open-deveco")
    shutil.copyfile(icon, appdir / "open-deveco.png")
    (appdir / "AppRun").symlink_to("usr/lib/open-deveco/open-deveco")
    tools = Path(os.environ["RUNNER_TEMP"])
    image = DIST / artifact(target, "AppImage")
    run(tools / "appimagetool-x86_64.AppImage", "--appimage-extract-and-run",
        "--runtime-file", tools / "runtime-x86_64", appdir, image,
        env={**os.environ, "ARCH": "x86_64"})
    run(image, "--appimage-extract-and-run", "--headless", timeout=90)
