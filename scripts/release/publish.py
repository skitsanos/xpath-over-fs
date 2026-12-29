"""Publish only the complete, verified draft for the original tag push."""

import json
import os
import subprocess
from pathlib import Path

from release import assets, release_tag


def gh(*args):
    return subprocess.check_output(["gh", *args], text=True).strip()


def check_remote_tag(tag, commit):
    obj = json.loads(gh("api", f"repos/{{owner}}/{{repo}}/git/ref/tags/{tag}"))[
        "object"
    ]
    # A lightweight ref points directly to a commit. Peel annotated tags.
    while obj["type"] == "tag":
        obj = json.loads(gh("api", f"repos/{{owner}}/{{repo}}/git/tags/{obj['sha']}"))[
            "object"
        ]
    if obj["type"] != "commit" or obj["sha"] != commit:
        raise ValueError(f"{tag} no longer points at {commit}")


def check_upload(tag, hashes, *, draft):
    record = json.loads(
        gh("release", "view", tag, "--json", "tagName,isDraft,isPrerelease,assets,url")
    )
    if (record["tagName"], record["isDraft"], record["isPrerelease"]) != (
        tag,
        draft,
        "-" in tag,
    ):
        raise ValueError(f"Unexpected release state for {tag}")
    uploaded = {
        a["name"]: a["digest"] for a in record["assets"] if a["state"] == "uploaded"
    }
    if len(record["assets"]) != len(hashes) or uploaded != {
        name: "sha256:" + digest for name, digest in hashes.items()
    }:
        raise ValueError(f"GitHub asset digests do not match {tag}")
    return record["url"]


def notes(tag):
    docs = f"{os.environ['GITHUB_SERVER_URL']}/{os.environ['GITHUB_REPOSITORY']}/blob/{tag}/docs"
    return f"""Query local folders with XPath using the [xfsq CLI]({docs}/cli.md) or
the optional [xfsq-mcp server]({docs}/mcp.md). Each archive includes both
executables, the [agent skill and cookbook]({docs}/agent-guide.md), and the JSON schema.

Choose `aarch64` for Apple Silicon or Linux ARM64, and `x86_64` for Intel Macs,
Linux x64 or Windows x64. Verify the archive against `SHA256SUMS`, then extract it.
Run `./xfsq --version` or `.\\xfsq.exe --version` in PowerShell.
The macOS builds are not notarized. Windows binaries have no publisher signature."""


def publish(directory, tag, commit):
    hashes = assets(directory, tag)
    check_remote_tag(tag, commit)
    existing = gh(
        "api",
        "--paginate",
        "repos/{owner}/{repo}/releases?per_page=100",
        "--jq",
        ".[].tag_name",
    ).splitlines()
    if tag in existing:
        raise ValueError(f"A release or draft already exists for {tag}")

    flags = ["--prerelease", "--latest=false"] if "-" in tag else []
    gh(
        "release",
        "create",
        tag,
        "--draft",
        "--verify-tag",
        "--target",
        commit,
        "--title",
        f"XPath over Filesystem {tag}",
        "--generate-notes",
        "--notes",
        notes(tag),
        *flags,
        *(str(directory / name) for name in hashes),
    )
    check_upload(tag, hashes, draft=True)
    check_remote_tag(tag, commit)
    gh("release", "edit", tag, "--draft=false", *flags)
    return check_upload(tag, hashes, draft=False)


if __name__ == "__main__":
    if (
        os.environ["GITHUB_EVENT_NAME"] != "push"
        or os.environ["GITHUB_REF_TYPE"] != "tag"
    ):
        raise SystemExit("Publication requires a tag push")
    tag = release_tag(pushed=os.environ["GITHUB_REF_NAME"])
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    print(publish(Path("dist"), tag, commit))
