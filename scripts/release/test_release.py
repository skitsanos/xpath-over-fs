"""Exercise packaging and GitHub release gates without publishing anything."""

import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import package
import publish
import release


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.dist = self.root / "dist"
        self.dist.mkdir()
        self.tag = "v2.3.4"

    def stage(self):
        for target in release.RUNNERS:
            name = release.archive_name(self.tag, target)
            (self.dist / name).write_bytes(target.encode())
        return release.assets(self.dist, self.tag, assemble=True)

    def test_tag_matches_manifest_and_lock(self):
        package_info = 'name = "xpath-over-fs"\nversion = "2.3.4"'
        (self.root / "Cargo.toml").write_text("[package]\n" + package_info)
        lock = self.root / "Cargo.lock"
        lock.write_text("[[package]]\n" + package_info)
        self.assertEqual(release.release_tag(self.root), self.tag)
        self.assertEqual(release.release_tag(self.root, self.tag), self.tag)
        for tag in ["v2.3.5", "2.3.4", "v2.3.4-rc.1", "v2.3.4\nfoo=bar"]:
            with self.assertRaises(ValueError):
                release.release_tag(self.root, tag)
        lock.write_text("[[package]]\n" + package_info.replace("2.3.4", "2.3.3"))
        with self.assertRaises(ValueError):
            release.release_tag(self.root, self.tag)

    def test_archives_preserve_files_and_executable_bits(self):
        self.assertEqual(len(release.RUNNERS), 5)
        for target in release.RUNNERS:
            windows = "windows" in target
            ext = ".exe" if windows else ""
            files = {name + ext: name.encode() for name in package.BINARIES}
            files["skills/xfsq/SKILL.md"] = b"skill"
            archive = package.write_archive(
                self.dist, self.tag, target, files, 1700000000
            )
            self.assertTrue(archive.name.endswith(".zip" if windows else ".tar.gz"))
            root = package.verify_archive(archive, self.root / target, files)
            self.assertEqual(root.name, f"xfsq-{self.tag}-{target}")
            if not windows and os.name != "nt":
                for name in package.BINARIES:
                    self.assertTrue(os.access(root / name, os.X_OK))

    def test_missing_extra_and_changed_archives(self):
        with self.assertRaises(ValueError):
            release.assets(self.dist, self.tag, assemble=True)
        hashes = self.stage()
        self.assertEqual(len(hashes), 6)
        self.assertEqual(release.assets(self.dist, self.tag), hashes)
        extra = self.dist / "extra"
        extra.write_bytes(b"unexpected")
        with self.assertRaises(ValueError):
            release.assets(self.dist, self.tag)
        extra.unlink()
        (self.dist / next(iter(hashes))).write_bytes(b"changed")
        with self.assertRaises(ValueError):
            release.assets(self.dist, self.tag)

    @patch("publish.gh")
    def test_lightweight_and_annotated_tags(self, gh):
        ref = json.dumps({"object": {"type": "tag", "sha": "annotation"}})
        commit = json.dumps({"object": {"type": "commit", "sha": "expected"}})
        gh.side_effect = [commit, ref, commit, commit]
        publish.check_remote_tag(self.tag, "expected")
        publish.check_remote_tag(self.tag, "expected")
        with self.assertRaises(ValueError):
            publish.check_remote_tag(self.tag, "other")

    @patch("publish.gh", return_value="v2.3.4")
    @patch("publish.check_remote_tag")
    def test_refuse_existing_release(self, check, gh):
        self.stage()
        with self.assertRaisesRegex(ValueError, "already exists"):
            publish.publish(self.dist, self.tag, "commit")
        self.assertEqual(gh.call_count, 1)
        check.assert_called_once_with(self.tag, "commit")

    def upload(self, hashes, draft):
        return json.dumps(
            {
                "tagName": self.tag,
                "isDraft": draft,
                "isPrerelease": "-" in self.tag,
                "url": "release-url",
                "assets": [
                    {"name": name, "state": "uploaded", "digest": "sha256:" + digest}
                    for name, digest in hashes.items()
                ],
            }
        )

    @patch.dict(
        os.environ,
        GITHUB_SERVER_URL="https://github.com",
        GITHUB_REPOSITORY="owner/test",
    )
    @patch("publish.check_remote_tag")
    @patch("publish.gh")
    def test_prerelease_verifies_draft_before_publishing(self, gh, check):
        self.tag += "-rc.1"
        hashes = self.stage()
        gh.side_effect = [
            "",
            "",
            self.upload(hashes, True),
            "",
            self.upload(hashes, False),
        ]
        self.assertEqual(publish.publish(self.dist, self.tag, "commit"), "release-url")
        create, view, edit = [c.args for c in gh.call_args_list[1:4]]
        self.assertIn("--draft", create)
        self.assertIn("--verify-tag", create)
        self.assertIn("--generate-notes", create)
        self.assertEqual(view[1], "view")
        self.assertIn("--draft=false", edit)
        for command in [create, edit]:
            self.assertIn("--prerelease", command)
            self.assertIn("--latest=false", command)
        self.assertEqual(check.call_count, 2)

    @patch.dict(
        os.environ,
        GITHUB_SERVER_URL="https://github.com",
        GITHUB_REPOSITORY="owner/test",
    )
    @patch("publish.check_remote_tag")
    @patch("publish.gh")
    def test_corrupt_upload_never_publishes(self, gh, check):
        hashes = self.stage()
        hashes[release.MANIFEST] = "incorrect"
        gh.side_effect = ["", "", self.upload(hashes, True)]
        with self.assertRaisesRegex(ValueError, "digests"):
            publish.publish(self.dist, self.tag, "commit")
        self.assertEqual(gh.call_count, 3)
        self.assertNotIn("--prerelease", gh.call_args_list[1].args)
