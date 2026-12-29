"""Collect notices for the normal and build dependencies of one locked target."""

import json
import subprocess
from pathlib import Path


def cargo(command, target, *options):
    return subprocess.check_output(
        ["cargo", command, "--locked", "--features", "mcp", *options, target],
        encoding="utf-8",
    )


def notices(target):
    tree = cargo(
        "tree", target, "--edges", "normal,build", "--prefix", "none", "--target"
    )
    dependencies = {tuple(line.split()[:2]) for line in tree.splitlines()}
    metadata = json.loads(
        cargo("metadata", target, "--format-version", "1", "--filter-platform")
    )
    sections = ["Third-party notices for xfsq and xfsq-mcp", target]
    texts = {}
    for package in metadata["packages"]:
        key = (package["name"], "v" + package["version"])
        if key not in dependencies:
            continue
        dependencies.remove(key)
        if package["id"] == metadata["resolve"]["root"]:
            continue
        directory = Path(package["manifest_path"]).parent
        files = sorted(
            f
            for f in directory.iterdir()
            if f.is_file()
            and f.name.upper().startswith(("LICENSE", "COPYING", "NOTICE", "UNLICENSE"))
        )
        if not files:
            raise ValueError(f"Review missing license files for {key}")
        name = " ".join(key)
        sections.append(f"{name} ({package['license']})")
        for path in files:
            text = path.read_text(encoding="utf-8").strip()
            texts.setdefault(text, []).append(f"{name} / {path.name}")
    if dependencies:
        raise ValueError(f"Missing packages in metadata: {dependencies}")

    sections.extend(
        [
            "",
            "Rust standard library",
            "Copyright The Rust Project Contributors",
            "https://github.com/rust-lang/rust/blob/master/LICENSE-APACHE",
        ]
    )
    for text, labels in texts.items():
        sections.extend(["", "=" * 64, *labels, "", text])
    if target.endswith("-musl"):
        copyright_file = Path(__file__).with_name("musl-COPYRIGHT")
        sections.extend(
            ["", "=" * 64, "musl libc", "", copyright_file.read_text(encoding="utf-8")]
        )
    return ("\n".join(sections) + "\n").encode()
