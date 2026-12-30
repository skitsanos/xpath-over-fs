"""Replay a partial build using ordinary files and no remote credentials."""

import tempfile
import unittest
import zipfile
from pathlib import Path

import recover
import release


class RecoveryTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.dist = root / "dist"
        self.dist.mkdir()
        self.wrapper = root / "artifact.zip"
        self.tag = "v1.2.3"

    def stage(self, record, target):
        return recover.stage(
            record,
            self.wrapper,
            self.dist,
            tag=self.tag,
            commit="abc",
            run=10,
            target=target,
        )

    def artifact(self, target, name=None):
        with zipfile.ZipFile(self.wrapper, "w") as archive:
            archive.writestr(name or release.archive_name(self.tag, target), target)
        return {
            "workflow_run": {
                "id": 10,
                "head_branch": self.tag,
                "head_sha": "abc",
                "repository_id": 1,
                "head_repository_id": 1,
            },
            "expired": False,
            "name": f"package-{target}",
            "digest": "sha256:" + release.digest(self.wrapper),
        }

    def test_mix_verified_and_native_packages(self):
        local = "aarch64-apple-darwin"
        for target in release.RUNNERS:
            if target == local:
                continue
            record = self.artifact(target)
            self.stage(record, target)
            with self.assertRaises(FileExistsError):
                self.stage(record, target)
        with self.assertRaises(ValueError):
            release.assets(self.dist, self.tag, assemble=True)
        (self.dist / release.archive_name(self.tag, local)).write_bytes(b"native")
        hashes = release.assets(self.dist, self.tag, assemble=True)
        self.assertEqual(len(hashes), 6)
        self.assertEqual(release.assets(self.dist, self.tag), hashes)

    def test_mismatches_leave_staging_empty(self):
        target = next(iter(release.RUNNERS))
        record = self.artifact(target)
        for key in ["id", "head_sha", "head_branch", "head_repository_id"]:
            wrong = record["workflow_run"] | {key: "wrong"}
            with self.assertRaises(ValueError):
                self.stage(record | {"workflow_run": wrong}, target)
        for change in [{"digest": ""}, {"name": "other"}, {"expired": True}]:
            with self.assertRaises(ValueError):
                self.stage(record | change, target)
        with self.assertRaises(ValueError):
            self.stage(self.artifact(target, "../unexpected"), target)
        self.assertEqual(list(self.dist.iterdir()), [])
