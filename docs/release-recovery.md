# Recovering a release during a runner shortage

Use this procedure for a hosted runner allocation failure. A test failure, a changed tag or an unverifiable build stops recovery. Keep the existing public release available while investigating.

## Decide whether to proceed

1. Record the repository, version, original push run ID, attempt numbers, runner annotations and exact commit. Check the original event, workflow path, tag and SHA with `gh run view "$run" --json event,workflowName,headBranch,headSha,attempt,status,jobs,url` and the run's Actions page. Verify the [native qualification](../.github/workflows/native.yml) on that commit. Check every successful build job and its extracted-package tests.
2. Wait while a runner is still queued. Retry failed jobs on the original tag push after a transient allocation failure. Recheck artifact IDs after every attempt. A newer attempt can replace an artifact. If capacity does not recover, defer the release unless the maintainer explicitly authorizes a substitute native build and identifies its target.
3. Before any manual publication, establish a single publisher. Inspect active attempts, pending approvals, drafts and public releases with write-authorized visibility. Wait for competing jobs to finish or arrange an authorized cancellation. An existing release or draft blocks publication. If the hosted job finishes late, compare evidence and keep the published assets intact. A duplicate-publication refusal needs no retry.
4. An offline rehearsal may compare an already published version in a temporary directory. It must stop after verification. Never move a tag, overwrite a package or use a manual dispatch to simulate a tag push.

## Rebuild only the missing target

Use a fresh detached checkout of the original tag on the matching OS and CPU. Set `tag`, `run`, `commit` and `target` from the verified records. Check that the local tag peels to that commit, the remote tag still points there, the checkout is clean, and Cargo's manifest and lockfile agree. For example, in a shell with Python 3.15 and the repository's `gh` identity available, run

```sh
set -eu
export PYTHONDONTWRITEBYTECODE=1
test -z "$(git status --porcelain)"
test "$(git rev-parse HEAD)" = "$commit"
test "$(git rev-parse "refs/tags/$tag^{commit}")" = "$commit"
PYTHONPATH=scripts/release python - "$tag" "$commit" <<'PY'
import sys, release, publish
publish.check_remote_tag(release.release_tag(pushed=sys.argv[1]), sys.argv[2])
PY
rustc -vV
cargo -V
python --version
```

Record host, CPU, compiler, linker, SDK, target, flags and package versions. Use the same toolchain as the successful jobs and the exact target in the [matrix](../scripts/release/release.py). Keep dependency caches and credentials outside the package. Record local path remapping and inspect both executables for embedded private paths. On the v0.6.2 Apple Silicon replay, the following mapping reproduced the public archive. A different replacement prefix changed both executable digests.

```sh
export RUSTFLAGS="--remap-path-prefix=$HOME=/build"
python -m pip install mcp==2.4.1
cargo test --locked --target "$target"
cargo test --locked --target "$target" --all-features
cargo build --locked --release --bins --features mcp --target "$target"
python scripts/release/package.py "$target"
```

Use a dedicated Python environment and an initially absent `dist` directory. Packaging checks extraction, CLI version, recipes and MCP calls against the extracted executables. Save logs and the native archive SHA-256 separately. Recheck the digest after any transfer.

## Recover verified hosted packages

Use an authenticated, read-only download from the expected repository. For each successful job, record its attempt, target, artifact ID, expiry and wrapper digest. Confirm the job uploaded `package-$hosted` for the expected target. Set `evidence` to an empty directory outside the checkout and `artifact` to the artifact ID. Run once per reused target, from the clean tagged source with the native archive already in `dist`.

```sh
gh api "repos/{owner}/{repo}/actions/artifacts/$artifact" > "$evidence/$artifact.json"
gh api "repos/{owner}/{repo}/actions/artifacts/$artifact/zip" > "$evidence/$artifact.zip"
python scripts/release/recover.py "$tag" "$run" "$hosted" \
  "$evidence/$artifact.json" "$evidence/$artifact.zip" dist
```

The [helper](../scripts/release/recover.py) checks the saved GitHub record against the run, tag, checked-out commit and target. It checks the ZIP digest before opening it and accepts only the expected single archive. Record the printed inner digest too. Use trusted GitHub metadata, since the helper cannot authenticate a local record. For older tags without the helper, run a reviewed copy alongside its matching `release.py` from a separate tools folder while keeping the tagged checkout as the working directory. Start with fresh staging after a failed transfer. Defer if provenance or digests cannot be verified.

## Assemble and verify

Run `python scripts/release/release.py assemble` in the tagged checkout. Require all five expected archives and only those archives before assembly. From `dist`, run `shasum -a 256 -c SHA256SUMS` or `sha256sum --check SHA256SUMS`. Record the manifest's own digest. Run `python -m unittest discover -s scripts/release -v` in the checkout containing the recovery tools to exercise rejection of incorrect origins, changed bytes and existing releases. **End a rehearsal here.**

For an explicitly authorized release exception, repeat the remote tag, active publisher and existing release checks. Follow the [draft verification sequence](../scripts/release/publish.py) under the maintainer's release identity. Create a draft for the existing verified tag with exactly six assets. Include the run, successful hosted targets, substitute build origin, reason, toolchain, path handling and tests in the notes. Preserve prerelease and latest flags. Require every uploaded asset state, name and SHA-256 to match the local set. Recheck the tag and draft immediately before publishing. Any discrepancy leaves the draft unpublished for investigation.

After publication, verify the release state, flags and all six public digests, download into an empty directory and verify the checksum manifest again. Archive the evidence outside the release. Never replace published bytes. Use a new version for corrections.
