"""Package the two binaries and smoke test the extracted archive on its native runner."""

import gzip
import io
import os
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile
from pathlib import Path

from notices import notices
from release import archive_name, release_tag

SUPPORT = (
    "skills/xfsq/SKILL.md",
    "skills/xfsq/agents/openai.yaml",
    "skills/xfsq/references/cookbook.md",
)
BINARIES = ("xfsq", "xfsq-mcp")


def readme(tag, windows):
    command = r".\xfsq.exe" if windows else "./xfsq"
    docs = f"https://github.com/skitsanos/xpath-over-fs/blob/{tag}/docs"
    return f"""XPath over Filesystem {tag}

From the extracted folder, try these commands in {"PowerShell" if windows else "a shell"}.

{command} --version
{command} --strict --json . 'count(//file)'
{command} . "//directory[file[@extension='pdf']]"

Replace the dot with your directory. Add the extracted folder to PATH to
use xfsq from anywhere. Exit 1 may indicate skipped entries. Use --strict
when a complete result is required.

The optional xfsq-mcp server uses stdio. Configure a trusted local client
with --workspace ID ABSOLUTE_DIRECTORY. Only grant access to approved
trees. Use host isolation if concurrent path replacement is possible.

CLI guide      {docs}/cli.md
MCP setup      {docs}/mcp.md
Agent guide    {docs}/agent-guide.md
JSON contract  {docs}/json.md
Cookbook       skills/xfsq/references/cookbook.md
""".encode()


def payload(tag, target, binaries):
    windows = "windows" in target
    files = {path: Path(path).read_bytes() for path in SUPPORT}
    files["xfsq-v1.schema.json"] = Path("docs/xfsq-v1.schema.json").read_bytes()
    files["THIRD-PARTY-NOTICES.txt"] = notices(target)
    files["README.txt"] = readme(tag, windows)
    for binary in BINARIES:
        name = binary + (".exe" if windows else "")
        files[name] = (binaries / name).read_bytes()
    return files


def write_archive(output, tag, target, files, stamp):
    path = output / archive_name(tag, target)
    folder = f"xfsq-{tag}-{target}"
    if path.suffix == ".zip":
        with zipfile.ZipFile(path, "w") as archive:
            for name, data in sorted(files.items()):
                entry = zipfile.ZipInfo(f"{folder}/{name}", time.gmtime(stamp)[:6])
                archive.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED)
    else:
        with (
            path.open("wb") as stream,
            gzip.GzipFile(
                filename="", fileobj=stream, mode="wb", mtime=stamp
            ) as compressed,
            tarfile.open(
                fileobj=compressed, mode="w", format=tarfile.USTAR_FORMAT
            ) as archive,
        ):
            for name, data in sorted(files.items()):
                info = tarfile.TarInfo(f"{folder}/{name}")
                info.mode = 0o755 if name in BINARIES else 0o644
                info.size, info.mtime = len(data), stamp
                archive.addfile(info, io.BytesIO(data))
    return path


def verify_archive(path, directory, files):
    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as archive:
            archive.extractall(directory)
    else:
        with tarfile.open(path) as archive:
            archive.extractall(directory, filter="data")
    (root,) = directory.iterdir()
    extracted = {
        p.relative_to(root).as_posix(): p.read_bytes()
        for p in root.rglob("*")
        if p.is_file()
    }
    if extracted != files:
        raise ValueError(f"Archive contents changed in {path}")
    return root


def smoke_test(directory, tag):
    ext = ".exe" if os.name == "nt" else ""
    cli = directory / ("xfsq" + ext)
    version = subprocess.check_output([cli, "--version"], text=True).strip()
    if version != f"xfsq {tag[1:]}":
        raise ValueError(f"Unexpected CLI version: {version}")
    env = dict(os.environ, PATH=str(directory) + os.pathsep + os.environ["PATH"])
    subprocess.run(
        [sys.executable, "-B", "scripts/agent_check.py"], env=env, check=True
    )


def main(target):
    tag = release_tag()
    build = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / target / "release"
    output = Path("dist")
    output.mkdir(exist_ok=True)
    stamp = int(subprocess.check_output(["git", "show", "-s", "--format=%ct", "HEAD"]))
    files = payload(tag, target, build)
    path = write_archive(output, tag, target, files, stamp)
    with tempfile.TemporaryDirectory() as temp:
        extracted = verify_archive(path, Path(temp), files)
        smoke_test(extracted, tag)
    print(f"Verified {path}")


if __name__ == "__main__":
    main(sys.argv[1])
