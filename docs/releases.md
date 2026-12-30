# Releasing xfsq

[Release binaries](../.github/workflows/release.yml) builds the CLI and the optional MCP server together. A [manual run](https://github.com/skitsanos/xpath-over-fs/actions/workflows/release.yml) rehearses the build, tests and packaging. **Only a new version tag pushed to GitHub can publish.** An ordinary push to `main` does not start a release.

## Prepare a version

1. Set the package version in `Cargo.toml`, refresh `Cargo.lock` with `cargo check` and review the diff. Update version-specific documentation. Commit the changes and push the intended release commit.
2. To rehearse, select **Run workflow** on the intended branch or run `gh workflow run release.yml --ref main`. Confirm that all five jobs built their packages, `assemble` passed and `publish` was skipped. Download the combined `verified-v<VERSION>` artifact to inspect the archives. Rehearsals use the branch's package version and are retained for seven days. They can differ from an existing public release of that version.
3. When ready to publish, create a new tag at the reviewed commit. Both annotated and lightweight tags work. For example, from a clean checkout of the intended release commit with Python 3.15 available, run

```sh
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
git tag -a "v$version" -m "XPath over Filesystem v$version" HEAD &&
  git push origin "refs/tags/v$version"
```

The [tag filter](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#onpushbranchestagsbranches-ignoretags-ignore) selects names beginning with `v` and a digit. The name must exactly match `vMAJOR.MINOR.PATCH` or `vMAJOR.MINOR.PATCH-PRERELEASE` from the package and lockfile. A version such as `1.2.3-rc.1` creates a prerelease and leaves the latest stable release in place. Build metadata with `+` is unsupported. A deletion or forced tag update cannot publish through this workflow.

## What runs

The planning job validates versions and runs packaging tests, formatting and default and all-feature Clippy. The [target list](../scripts/release/release.py) drives the build matrix and the expected filenames.

| Platform | Targets | Format |
|---|---|---|
| Linux | `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` | `.tar.gz` |
| macOS | `x86_64-apple-darwin`, `aarch64-apple-darwin` | `.tar.gz` |
| Windows | `x86_64-pc-windows-msvc` | `.zip` |

Each [hosted runner](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) runs locked default and all-feature Rust tests for its target. It builds optimized binaries with the `mcp` feature, creates `xfsq-v<VERSION>-<TARGET>` with the extension above and extracts the archive. It verifies all files and runs the CLI recipes and Python MCP client against the extracted binaries. The separate [native qualification workflow](../.github/workflows/native.yml) also runs release-profile Rust tests and a benchmark sample.

Both executables, the agent skill and cookbook, JSON schema, quick start and third-party notices travel together. The [notices script](../scripts/release/notices.py) collects the license files of the locked normal and build dependencies. The [musl copyright notice](../scripts/release/musl-COPYRIGHT) is bundled for Linux. Review it against [upstream](https://git.musl-libc.org/cgit/musl/tree/COPYRIGHT) when changing the toolchain. This workflow does not notarize macOS executables or sign Windows executables.

## Publication and recovery

Assembly requires the exact five nonempty archives. It writes one sorted `SHA256SUMS` manifest and checks it before saving the combined artifact. With all six files in the same folder, run `sha256sum --check SHA256SUMS` on Linux or `shasum -a 256 -c SHA256SUMS` on macOS. In PowerShell, compare `Get-FileHash -Algorithm SHA256 .\*.zip` with the matching line in `SHA256SUMS`.

Only the publish job has `contents: write`. The [publisher](../scripts/release/publish.py) uses the workflow's GitHub token. It checks the remote tag against the checked-out commit and rejects an existing release or draft. It [creates a draft](https://cli.github.com/manual/gh_release_create) with installation instructions and generated release notes, compares GitHub's six asset digests with local files, rechecks the tag, publishes and checks the public release metadata again.

- For a transient build failure, rerun the failed jobs on the original tag event. A manual rehearsal cannot publish.
- If an upload failed, inspect the draft, assets and tag first. An existing draft blocks another attempt. Resolve the incomplete draft before rerunning. Preserve any published release.
- If the code or version needs correction, use a fresh version and tag. Do not move an existing release tag.

If repeated attempts cannot acquire a native runner, follow the [runner shortage procedure](release-recovery.md). The [offline staging tool](../scripts/release/recover.py) verifies one hosted artifact at a time. It cannot publish a release.
