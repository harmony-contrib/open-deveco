"""Create an x64 WiX installer and portable archive from the same staged files."""
import os
from pathlib import Path
import shutil
import xml.etree.ElementTree as ET

from layout import DIST, NAME, ROOT, artifact, run, smoke, stage, version


def installer_xml(directory):
    wix = ET.Element("Wix", xmlns="http://schemas.microsoft.com/wix/2006/wi")
    product = ET.SubElement(wix, "Product", Id="*", Name=NAME, Language="1033",
                            Manufacturer="Open-DevEco", Version=version().split("-")[0],
                            UpgradeCode="1A8170DB-1185-4B76-8AB0-B294A9A658E3")
    ET.SubElement(product, "Package", InstallerVersion="500", Compressed="yes",
                  InstallScope="perMachine", Platform="x64")
    ET.SubElement(product, "MajorUpgrade", AllowSameVersionUpgrades="yes",
                  DowngradeErrorMessage="A newer Open-DevEco version is installed.")
    ET.SubElement(product, "MediaTemplate", EmbedCab="yes")
    root = ET.SubElement(product, "Directory", Id="TARGETDIR", Name="SourceDir")
    ET.SubElement(root, "Directory", Id="ProgramMenuFolder")
    programs = ET.SubElement(root, "Directory", Id="ProgramFiles64Folder")
    install = ET.SubElement(programs, "Directory", Id="INSTALLFOLDER", Name=NAME)
    feature = ET.SubElement(product, "Feature", Id="Desktop", Title=NAME, Level="1")
    folders = {directory: install}
    for index, path in enumerate(sorted(directory.rglob("*"))):
        parent = folders[path.parent]
        if path.is_dir():
            folders[path] = ET.SubElement(parent, "Directory", Id=f"D{index}", Name=path.name)
            continue
        component = ET.SubElement(parent, "Component", Id=f"C{index}", Guid="*", Win64="yes")
        ET.SubElement(feature, "ComponentRef", Id=f"C{index}")
        file = ET.SubElement(component, "File", Id=f"F{index}", Source=str(path),
                             Name=path.name, KeyPath="yes")
        if path == directory / "open-deveco.exe":
            ET.SubElement(file, "Shortcut", Id="StartMenu", Directory="ProgramMenuFolder",
                          Name=NAME, WorkingDirectory="INSTALLFOLDER", Advertise="yes")
            # Offer Open With without replacing the user's default editor.
            for extension in ("ets", "ts", "js", "json5", "json"):
                key = rf"Software\Classes\.{extension}\OpenWithProgids"
                ET.SubElement(component, "RegistryValue", Root="HKLM", Key=key,
                              Name="OpenDevEco.Source", Type="string", Value="")
            ET.SubElement(component, "RegistryValue", Root="HKLM",
                          Key=r"Software\Classes\OpenDevEco.Source\shell\open\command",
                          Type="string", Value=f'"[#F{index}]" "%1"')
    return ET.ElementTree(wix)


def sign(path):
    if os.getenv("WINDOWS_CERTIFICATE"):
        run("pwsh", "-NoProfile", "-File", ROOT / "scripts/release/sign-windows.ps1", path)


def package(source, scratch, target):
    directory = stage(source, scratch / NAME, target)
    for name in ("open-deveco.exe", "arkts-lsp.exe"):
        sign(directory / name)
    smoke(directory)
    archive = DIST / artifact(target, "zip")
    shutil.make_archive(str(archive.with_suffix("")), "zip", scratch, NAME)
    tools = Path(os.environ["WIX"]) / "bin"
    source_xml = scratch / "installer.wxs"
    obj = scratch / "installer.wixobj"
    msi = DIST / artifact(target, "msi")
    installer_xml(directory).write(source_xml, encoding="utf-8", xml_declaration=True)
    run(tools / "candle.exe", "-arch", "x64", "-out", obj, source_xml)
    run(tools / "light.exe", "-spdb", "-out", msi, obj)
    sign(msi)
    # Administrative extraction validates the cabinet and installed layout without installing.
    extract = scratch / "extracted"
    run("msiexec.exe", "/a", msi, "/qn", f"TARGETDIR={extract}", timeout=180)
    host, = extract.rglob("open-deveco.exe")
    smoke(host.parent)
