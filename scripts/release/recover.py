"""Stage one verified Actions package for offline assembly. Never publish."""

import argparse
import json
import shutil
import subprocess
import zipfile
from pathlib import Path

from release import RUNNERS, archive_name, digest, release_tag


def stage(record, wrapper, directory, *, tag, commit, run, target):
    """Match the original tag run before opening its artifact ZIP."""
    workflow = record["workflow_run"]
    if (
        workflow["id"] != run
        or workflow["head_branch"] != tag
        or workflow["head_sha"] != commit
        or workflow["repository_id"] != workflow["head_repository_id"]
        or record["name"] != f"package-{target}"
        or record["expired"] is not False
    ):
        raise ValueError("Unexpected artifact origin or expired artifact")
    if record["digest"] != "sha256:" + digest(wrapper):
        raise ValueError("Actions artifact digest mismatch")
    name = archive_name(tag, target)
    output = directory / name
    with zipfile.ZipFile(wrapper) as archive:
        if archive.namelist() != [name] or not archive.getinfo(name).file_size:
            raise ValueError(f"Expected only {name} in the artifact")
        with archive.open(name) as source, output.open("xb") as dest:
            shutil.copyfileobj(source, dest)
    return digest(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    parser.add_argument("run", type=int)
    parser.add_argument("target", choices=RUNNERS)
    parser.add_argument("record", type=Path)
    parser.add_argument("wrapper", type=Path)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    tag = release_tag(pushed=args.tag)
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    record = json.loads(args.record.read_text(encoding="utf-8"))
    checksum = stage(
        record,
        args.wrapper,
        args.directory,
        tag=tag,
        commit=commit,
        run=args.run,
        target=args.target,
    )
    print(f"Artifact {record['id']} at {commit}")
    print(f"{checksum}  {archive_name(tag, args.target)}")


if __name__ == "__main__":
    main()
