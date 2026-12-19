"""Reject partial or mixed-version artifacts before producing the release manifest."""
from hashlib import file_digest

from layout import DIST, FORMATS, artifact


def manifest(folder):
    required = {artifact(os_name, ext) for os_name, exts in FORMATS.items() for ext in exts}
    output = folder / "SHA256SUMS.txt"
    actual = {item.name for item in folder.iterdir() if item != output}
    if actual != required:
        raise ValueError(f"Missing {sorted(required - actual)}, unexpected {sorted(actual - required)}")
    lines = []
    for name in sorted(required):
        path = folder / name
        if path.is_symlink() or not path.is_file() or not path.stat().st_size:
            raise ValueError(f"Missing or invalid package {name}")
        with path.open("rb") as stream:
            lines.append(f"{file_digest(stream, 'sha256').hexdigest()}  {name}\n")
    output.write_text("".join(lines), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    manifest(DIST)
