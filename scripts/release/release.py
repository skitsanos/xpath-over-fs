"""Validate a tag and assemble a complete set of release assets."""

import hashlib
import json
import os
import re
import sys
import tomllib
from pathlib import Path

# Keep one target list for Actions, the archive format and the manifest.
RUNNERS = {
    "x86_64-unknown-linux-musl": "ubuntu-24.04",
    "aarch64-unknown-linux-musl": "ubuntu-24.04-arm",
    "x86_64-apple-darwin": "macos-26-intel",
    "aarch64-apple-darwin": "macos-26",
    "x86_64-pc-windows-msvc": "windows-2025",
}
MANIFEST = "SHA256SUMS"


def release_tag(root=Path("."), pushed=None):
    package = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))[
        "package"
    ]
    version = package["version"]
    # Cargo validates SemVer during the locked build. Exclude build metadata
    # because GitHub may rewrite '+' in uploaded asset names.
    if not re.fullmatch(
        r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?", version
    ):
        raise ValueError(f"Unsupported package version {version!r}")
    lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
    if not any(
        p["name"] == package["name"] and p["version"] == version and "source" not in p
        for p in lock["package"]
    ):
        raise ValueError("Update Cargo.lock to match Cargo.toml")
    tag = "v" + version
    if pushed is not None and pushed != tag:
        raise ValueError(f"Expected {tag}, got {pushed!r}")
    return tag


def archive_name(tag, target):
    if target not in RUNNERS:
        raise ValueError(f"Unexpected target {target!r}")
    extension = ".zip" if "windows" in target else ".tar.gz"
    return f"xfsq-{tag}-{target}{extension}"


def digest(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size == 0:
        raise ValueError(f"Expected a nonempty regular file at {path}")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def assets(directory, tag, *, assemble=False):
    names = {archive_name(tag, target) for target in RUNNERS}
    expected = names if assemble else names | {MANIFEST}
    actual = {p.name for p in directory.iterdir()}
    if expected != actual:
        raise ValueError(
            f"Missing or unexpected release files: {sorted(expected ^ actual)}"
        )
    hashes = {name: digest(directory / name) for name in sorted(names)}
    content = "".join(f"{sha}  {name}\n" for name, sha in hashes.items()).encode()
    manifest = directory / MANIFEST
    if assemble:
        manifest.write_bytes(content)
    hashes[MANIFEST] = digest(manifest)
    if manifest.read_bytes() != content:
        raise ValueError("SHA256SUMS does not match the release archives")
    return hashes


def plan():
    pushed = (
        os.environ["GITHUB_REF_NAME"]
        if os.environ["GITHUB_EVENT_NAME"] == "push"
        else None
    )
    tag = release_tag(pushed=pushed)
    matrix = {
        "include": [{"target": t, "os": os_name} for t, os_name in RUNNERS.items()]
    }
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"tag={tag}", file=output)
        print(f"matrix={json.dumps(matrix)}", file=output)


if __name__ == "__main__":
    if sys.argv[1:] == ["plan"]:
        plan()
    elif sys.argv[1:] == ["assemble"]:
        assets(Path("dist"), release_tag(), assemble=True)
    else:
        sys.exit("Usage: release.py plan | assemble")
