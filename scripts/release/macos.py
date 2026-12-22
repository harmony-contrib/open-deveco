"""Stage an application bundle for the native architecture and sign it inside out."""
import base64
from contextlib import contextmanager
import os
import plistlib
import re
import secrets

from layout import CONFIG, DESKTOP, DIST, NAME, artifact, run, smoke, stage, version


@contextmanager
def signing_identity(scratch):
    certificate = os.environ.pop("MACOS_CERTIFICATE", "")
    password = os.environ.pop("MACOS_CERTIFICATE_PASSWORD", "")
    if not certificate:
        yield ["--sign", "-", "--timestamp=none"]
        return
    keychain = scratch / "build.keychain-db"
    archive = scratch / "identity.p12"
    archive.write_bytes(base64.b64decode(certificate))
    key = secrets.token_hex(32)
    run("security", "create-keychain", "-p", key, keychain)
    try:
        run("security", "unlock-keychain", "-p", key, keychain)
        run("security", "import", archive, "-k", keychain, "-P", password,
            "-T", "/usr/bin/codesign")
        run("security", "set-key-partition-list", "-S", "apple-tool:,apple:", "-s",
            "-k", key, keychain)
        output = run("security", "find-identity", "-v", "-p", "codesigning", keychain,
                     capture_output=True, text=True)
        matches = re.findall(r'([A-F0-9]{40}) "Developer ID Application:', output.stdout)
        if len(matches) != 1:
            raise ValueError("Expected one valid Developer ID Application identity")
        yield ["--keychain", keychain, "--sign", matches[0], "--timestamp", "--options", "runtime"]
    finally:
        run("security", "delete-keychain", keychain)


def package(source, scratch, target):
    root = scratch / "volume"
    app = root / (NAME + ".app")
    binaries = stage(source, app, target)
    iconset = scratch / "AppIcon.iconset"
    iconset.mkdir()
    for size in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            width = str(size * scale)
            filename = f"icon_{size}x{size}" + ("@2x" if scale == 2 else "") + ".png"
            run("sips", "-z", width, width, DESKTOP / CONFIG["icon"]["macos"],
                "--out", iconset / filename, capture_output=True)
    run("iconutil", "-c", "icns", iconset, "-o", app / "Contents/Resources/AppIcon.icns")
    with (app / "Contents/Info.plist").open("wb") as handle:
        plistlib.dump({
            "CFBundleName": NAME,
            "CFBundleIdentifier": CONFIG["id"],
            "CFBundleExecutable": "open-deveco",
            "CFBundleIconFile": "AppIcon",
            "CFBundlePackageType": "APPL",
            "CFBundleDocumentTypes": [
                {"CFBundleTypeName": "ArkTS project source", "CFBundleTypeRole": "Editor",
                 "LSHandlerRank": "Alternate", "CFBundleTypeExtensions": ["ets", "ts", "js", "json5", "json"]},
                {"CFBundleTypeName": "Project folder", "CFBundleTypeRole": "Editor",
                 "LSHandlerRank": "Alternate", "LSItemContentTypes": ["public.folder"]},
            ],
            "CFBundleShortVersionString": version().split("-")[0],
            "CFBundleVersion": str(CONFIG["build"]),
            "NSHighResolutionCapable": True,
        }, handle)
    with signing_identity(scratch) as options:
        for item in (binaries / "arkts-lsp", app):
            run("codesign", "--force", *options, item)
        run("codesign", "--verify", "--strict", "--deep", app)
        smoke(binaries)
        run("ditto", "-c", "-k", "--keepParent", app, DIST / artifact(target, "app.zip"))
        (root / "Applications").symlink_to("/Applications")
        image = DIST / artifact(target, "dmg")
        run("hdiutil", "create", "-ov", "-volname", NAME, "-srcfolder", root,
            "-format", "UDZO", image)
        if "--keychain" in options:
            run("codesign", "--force", *options, image)
        run("hdiutil", "verify", image)
