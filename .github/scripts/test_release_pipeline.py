"""Unit tests for .github/scripts/release_pipeline.py (stdlib only)."""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT_PATH = Path(__file__).with_name("release_pipeline.py")
SPEC = importlib.util.spec_from_file_location("release_pipeline", SCRIPT_PATH)
assert SPEC and SPEC.loader
rp = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(rp)


BASE_LOCK = """version = 4

[[package]]
name = "app"
version = "1.0.0"
dependencies = [
 "core 1.0.0",
 "serde",
]

[[package]]
name = "core"
version = "1.0.0"
dependencies = [
 "serde",
]

[[package]]
name = "serde"
version = "1.0.219"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aaaa"
"""


class TestLockfileClassification(unittest.TestCase):
    def test_local_version_only_bump_skips_warm(self):
        new_lock = BASE_LOCK.replace('version = "1.0.0"', 'version = "1.0.1"').replace(
            '"core 1.0.0"', '"core 1.0.1"'
        )
        should_warm, reason = rp.classify_lockfile_change(BASE_LOCK, new_lock)
        self.assertFalse(should_warm)
        self.assertEqual(reason, "local-version-only")

    def test_external_dep_version_change_triggers_warm(self):
        new_lock = BASE_LOCK.replace('version = "1.0.219"', 'version = "1.0.220"')
        should_warm, reason = rp.classify_lockfile_change(BASE_LOCK, new_lock)
        self.assertTrue(should_warm)
        self.assertEqual(reason, "external-deps-changed")

    def test_external_dep_checksum_change_triggers_warm(self):
        new_lock = BASE_LOCK.replace('checksum = "aaaa"', 'checksum = "bbbb"')
        should_warm, reason = rp.classify_lockfile_change(BASE_LOCK, new_lock)
        self.assertTrue(should_warm)
        self.assertEqual(reason, "external-deps-changed")

    def test_local_dep_added_triggers_warm(self):
        new_lock = BASE_LOCK.replace('"serde",\n]', '"serde",\n "tokio",\n]', 1)
        should_warm, reason = rp.classify_lockfile_change(BASE_LOCK, new_lock)
        self.assertTrue(should_warm)
        self.assertTrue(reason.startswith("local-deps-changed:"))

    def test_local_package_added_triggers_warm(self):
        new_lock = BASE_LOCK + '\n[[package]]\nname = "extra"\nversion = "0.1.0"\n'
        should_warm, reason = rp.classify_lockfile_change(BASE_LOCK, new_lock)
        self.assertTrue(should_warm)
        self.assertEqual(reason, "local-package-set-changed")

    def test_lockfile_metadata_change_triggers_warm(self):
        new_lock = BASE_LOCK.replace("version = 4", "version = 5")
        should_warm, reason = rp.classify_lockfile_change(BASE_LOCK, new_lock)
        self.assertTrue(should_warm)
        self.assertEqual(reason, "lockfile-metadata-changed")

    def test_invalid_toml_fails_safe_to_warm(self):
        should_warm, reason = rp.classify_lockfile_change(BASE_LOCK, "[[broken")
        self.assertTrue(should_warm)
        self.assertEqual(reason, "lockfile-parse-error")

    def test_missing_old_lockfile_fails_safe_to_warm(self):
        should_warm, reason = rp.classify_lockfile_change(None, BASE_LOCK)
        self.assertTrue(should_warm)
        self.assertEqual(reason, "lockfile-added-or-removed")

    def test_mismatched_local_dep_ref_triggers_warm(self):
        # core stays 1.0.0, but app suddenly references core 1.0.1
        new_lock = BASE_LOCK.replace('"core 1.0.0"', '"core 1.0.1"')
        should_warm, reason = rp.classify_lockfile_change(BASE_LOCK, new_lock)
        self.assertTrue(should_warm)
        self.assertEqual(reason, "local-deps-changed:app")

    def test_duplicate_local_package_fails_safe_to_warm(self):
        new_lock = BASE_LOCK + '\n[[package]]\nname = "core"\nversion = "2.0.0"\n'
        should_warm, reason = rp.classify_lockfile_change(BASE_LOCK, new_lock)
        self.assertTrue(should_warm)
        self.assertEqual(reason, "duplicate-or-invalid-local-package")

    def test_missing_tomllib_fails_safe_to_warm(self):
        orig = rp.tomllib
        try:
            rp.tomllib = None
            should_warm, reason = rp.classify_lockfile_change(BASE_LOCK, BASE_LOCK)
            self.assertTrue(should_warm)
            self.assertEqual(reason, "tomllib-unavailable")
            self.assertTrue(
                rp.toolchain_changed(
                    "rust-toolchain.toml",
                    '[toolchain]\nchannel = "1.100.1"\n',
                    '[toolchain]\nchannel = "1.100.1"\n',
                )
            )
        finally:
            rp.tomllib = orig


class TestToolchainChange(unittest.TestCase):
    def test_comment_only_change_ignored(self):
        old = '[toolchain]\nchannel = "1.100.1"\n'
        new = '# updated comment\n[toolchain]\nchannel = "1.100.1"\n'
        self.assertFalse(rp.toolchain_changed("rust-toolchain.toml", old, new))

    def test_channel_change_triggers_warm(self):
        old = '[toolchain]\nchannel = "1.99.1"\n'
        new = '[toolchain]\nchannel = "1.100.1"\n'
        self.assertTrue(rp.toolchain_changed("rust-toolchain.toml", old, new))


class TestReleaseProfileChange(unittest.TestCase):
    OLD = '[workspace.package]\nversion = "1.0.0"\n\n[profile.release]\nstrip = true\n'

    def test_version_dev_profile_and_comments_ignored(self):
        new = self.OLD.replace("1.0.0", "1.0.1") + "# note\n[profile.dev]\ndebug = false\n"
        self.assertFalse(rp.release_profile_changed(self.OLD, new))

    def test_release_and_package_override_changes_trigger_warm(self):
        self.assertTrue(rp.release_profile_changed(self.OLD, self.OLD + 'lto = "thin"\n'))
        override = self.OLD + '[profile.release.package.app]\nopt-level = "s"\n'
        self.assertTrue(rp.release_profile_changed(self.OLD, override))

    def test_missing_manifest_fails_safe_to_warm(self):
        self.assertTrue(rp.release_profile_changed(None, self.OLD))

    def test_profile_key_follows_only_the_release_profile(self):
        def key(manifest: str) -> str:
            with tempfile.TemporaryDirectory() as tmp:
                (Path(tmp) / "Cargo.toml").write_bytes(manifest.encode("utf-8"))
                env_file = Path(tmp) / "env"
                subprocess.check_output(
                    [sys.executable, str(SCRIPT_PATH), "profile-key"],
                    cwd=tmp, env={**os.environ, "GITHUB_ENV": str(env_file)},
                )
                return env_file.read_text(encoding="utf-8").strip()

        base = key(self.OLD)
        self.assertRegex(base, r"^RUST_CACHE_RELEASE_PROFILE=[0-9a-f]{16}$")
        # Windows checkouts and version bumps keep the key.
        self.assertEqual(base, key(self.OLD.replace("\n", "\r\n").replace("1.0.0", "1.0.1")))
        self.assertNotEqual(base, key(self.OLD + 'lto = "thin"\n'))

    def test_every_release_cache_user_exports_the_profile_key(self):
        workflows = SCRIPT_PATH.parent.parent / "workflows"
        for name in ("release-cache.yml", "release.yml", "macos-package.yml"):
            text = (workflows / name).read_text(encoding="utf-8")
            self.assertEqual(text.count("rust-cache@"), 1, name)
            self.assertIn("release_pipeline.py profile-key", text[: text.index("rust-cache@")], name)

    def test_detect_warm_reads_the_pushed_manifests(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)

            def git(*args: str) -> str:
                identity = ["-c", "user.name=test", "-c", "user.email=test@example.com"]
                return subprocess.check_output(["git", *identity, *args], cwd=repo, text=True).strip()

            def commit(manifest: str, lock: str) -> str:
                (repo / "Cargo.toml").write_text(manifest, encoding="utf-8")
                (repo / "Cargo.lock").write_text(lock, encoding="utf-8")
                git("add", "Cargo.toml", "Cargo.lock")
                git("-c", "commit.gpgsign=false", "commit", "-q", "-m", "test")
                return git("rev-parse", "HEAD")

            git("init", "-q")
            bumped_lock = BASE_LOCK.replace('version = "1.0.0"', 'version = "1.0.1"').replace(
                '"core 1.0.0"', '"core 1.0.1"'
            )
            bumped = self.OLD.replace("1.0.0", "1.0.1")
            base = commit(self.OLD, BASE_LOCK)
            version_only = commit(bumped, bumped_lock)
            profile = commit(bumped + 'lto = "thin"\n', bumped_lock)

            self.assertEqual(rp.detect_warm("push", base, version_only, repo)[:2], (False, "local-version-only"))
            self.assertEqual(
                rp.detect_warm("push", version_only, profile, repo)[:2], (True, "release-profile-changed")
            )
            # One push carrying both still warms.
            self.assertEqual(rp.detect_warm("push", base, profile, repo)[:2], (True, "release-profile-changed"))


class TestReleaseMetrics(unittest.TestCase):
    def test_hashes_complete_artifact(self):
        data = bytes(range(256)) * 4096 + b"last block"
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp) / "dist"
            dist.mkdir()
            (dist / "test.bin").write_bytes(data)
            result = subprocess.check_output([
                sys.executable, str(SCRIPT_PATH), "record-metrics",
                "--job", "build", "--os", "ubuntu-22.04", "--profile", "release",
                "--shared-key", "release-v2", "--cache-state", "exact",
                "--dist-dir", str(dist),
            ], cwd=tmp, text=True)
        self.assertEqual(json.loads(result.splitlines()[0])["dist_sha256"], {
            "test.bin": hashlib.sha256(data).hexdigest(),
        })


class TestCacheClassification(unittest.TestCase):
    def test_exact_hit(self):
        with tempfile.TemporaryDirectory() as tmp:
            state, _ = rp.classify_cache_state("true", Path(tmp) / "target", "release", Path(tmp) / ".cargo")
            self.assertEqual(state, "exact")

    def test_partial_hit_with_deps(self):
        with tempfile.TemporaryDirectory() as tmp:
            deps = Path(tmp) / "target" / "release" / "deps"
            deps.mkdir(parents=True)
            (deps / "libfoo.rlib").write_bytes(b"123")
            state, _ = rp.classify_cache_state("false", Path(tmp) / "target", "release", Path(tmp) / ".cargo")
            self.assertEqual(state, "partial")

    def test_partial_hit_with_target_triple_deps(self):
        with tempfile.TemporaryDirectory() as tmp:
            deps = Path(tmp) / "target" / "x86_64-apple-darwin" / "release" / "deps"
            deps.mkdir(parents=True)
            (deps / "libfoo.rlib").write_bytes(b"123")
            state, details = rp.classify_cache_state(
                "false",
                Path(tmp) / "target",
                "release",
                Path(tmp) / ".cargo",
                target="x86_64-apple-darwin",
            )
            self.assertEqual(state, "partial")
            self.assertTrue(details["deps_present"])

    def test_absent_when_empty(self):
        with tempfile.TemporaryDirectory() as tmp:
            state, _ = rp.classify_cache_state("false", Path(tmp) / "target", "release", Path(tmp) / ".cargo")
            self.assertEqual(state, "absent")


class TestActiveRunGuards(unittest.TestCase):
    def test_active_runs_filters_completed(self):
        def fake_api(_endpoint):
            return {
                "workflow_runs": [
                    {"id": 1, "status": "completed"},
                    {"id": 2, "status": "queued"},
                    {"id": 3, "status": "in_progress"},
                ]
            }

        active = rp.active_runs_for_workflow("o/r", "release.yml", api_fn=fake_api)
        self.assertEqual([r["id"] for r in active], [2, 3])

    def test_wait_ignores_completed_os_job(self):
        def fake_api(_endpoint):
            return {
                "jobs": [
                    {"name": "detect", "status": "completed", "labels": ["ubuntu-latest"]},
                    {"name": "warm (ubuntu-22.04)", "status": "completed", "labels": ["ubuntu-22.04"]},
                    {"name": "warm (windows-latest)", "status": "in_progress", "labels": ["windows-latest"]},
                ]
            }

        self.assertFalse(
            rp.active_warm_matches_os("o/r", {"id": 9, "status": "in_progress"}, "ubuntu-22.04", api_fn=fake_api)
        )
        self.assertTrue(
            rp.active_warm_matches_os("o/r", {"id": 9, "status": "in_progress"}, "windows-latest", api_fn=fake_api)
        )

    def test_wait_distinguishes_macos_targets_on_same_runner(self):
        def fake_api(_endpoint):
            return {
                "jobs": [
                    {"name": "detect", "status": "completed", "labels": ["ubuntu-latest"]},
                    {
                        "name": "warm (macos-15-intel, aarch64-apple-darwin)",
                        "status": "completed",
                        "labels": ["macos-15-intel"],
                    },
                    {
                        "name": "warm (macos-15-intel, x86_64-apple-darwin)",
                        "status": "in_progress",
                        "labels": ["macos-15-intel"],
                    },
                ]
            }

        self.assertFalse(
            rp.active_warm_matches_os(
                "o/r", {"id": 9, "status": "in_progress"}, "aarch64-apple-darwin", api_fn=fake_api
            )
        )
        self.assertTrue(
            rp.active_warm_matches_os(
                "o/r", {"id": 9, "status": "in_progress"}, "x86_64-apple-darwin", api_fn=fake_api
            )
        )


class TestCandidateTicket(unittest.TestCase):
    def setUp(self):
        self.items = [
            {"id": i, "name": f"release-{platform}-ctx", "expired": False,
             "digest": "sha256:" + str(i) * 64}
            for i, platform in enumerate(("windows", "linux", "macos-x86_64", "macos-arm64"), 1)
        ]
        self.result = {"total_count": 4, "artifacts": self.items}

    def test_ticket_matches_publishers_inventory(self):
        spec = importlib.util.spec_from_file_location("candidate", SCRIPT_PATH.parents[1] / "candidate.py")
        candidate = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(candidate)
        run = {
            "event": "workflow_dispatch", "head_branch": "main", "head_sha": "abc",
            "conclusion": "success", "status": "completed", "run_attempt": 1,
            "path": ".github/workflows/release.yml", "head_repository": {"full_name": "org/repo"},
        }
        candidate.api = lambda repo, path: self.result if path.endswith("/artifacts") else run
        _, ticket = candidate.inventory("org/repo", "42", "abc")
        self.assertEqual(rp.candidate_ticket("42", "-ctx", self.result), ticket)
        self.items[0]["digest"] = "sha256:" + "f" * 64
        self.assertNotEqual(rp.candidate_ticket("42", "-ctx", self.result), ticket)

    def test_rejects_missing_expired_or_wrong_artifacts(self):
        for changes in ({"expired": True}, {"digest": None}, {"name": "release-linux-ctx"}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                items = [self.items[0] | changes, *self.items[1:]]
                rp.candidate_ticket("42", "-ctx", {"total_count": 4, "artifacts": items})
        with self.assertRaises(ValueError):
            rp.candidate_ticket("42", "-ctx", self.result | {"total_count": 5})
        with self.assertRaises(ValueError):
            rp.candidate_ticket("42", "-other", self.result)


class TestCandidateEvidence(unittest.TestCase):
    def _base_run(self, **overrides):
        run = {
            "event": "workflow_dispatch",
            "head_branch": "main",
            "head_sha": "abc123",
            "conclusion": "success",
            "status": "completed",
            "run_attempt": 1,
            "path": ".github/workflows/release.yml",
            "head_repository": {"full_name": "javicordero/cajonera"},
        }
        run.update(overrides)
        return run

    def _base_jobs(self):
        return {
            "jobs": [
                {
                    "name": f"{operation} ({label})",
                    "status": "completed",
                    "conclusion": "success",
                    "run_attempt": 1,
                    "labels": [label],
                }
                for label in ("ubuntu-22.04", "windows-latest")
                for operation in ("build", "test")
            ]
        }

    def test_missing_release_tests_rejected(self):
        def fake_api(endpoint):
            if endpoint.endswith("/jobs?per_page=100"):
                data = self._base_jobs()
                data["jobs"][-1]["conclusion"] = "skipped"
                return data
            return self._base_run()

        with self.assertRaisesRegex(ValueError, "release tests for windows-latest"):
            rp.verify_candidate_evidence(
                "javicordero/cajonera", "42", "abc123", "cajonera",
                ["ubuntu-22.04", "windows-latest"], Path("dist"), api_fn=fake_api,
            )

    def test_valid_candidate_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            (dist / "cajonera-linux-x86_64.bin").write_bytes(b"linux")
            (dist / "cajonera-windows-x86_64.bin").write_bytes(b"win")

            def fake_api(endpoint):
                if endpoint.endswith("/jobs?per_page=100"):
                    return self._base_jobs()
                return self._base_run()

            res = rp.verify_candidate_evidence(
                "javicordero/cajonera",
                "42",
                "abc123",
                "cajonera",
                ["ubuntu-22.04", "windows-latest"],
                dist,
                api_fn=fake_api,
            )
            self.assertEqual(res["run_id"], "42")
            self.assertEqual(len(res["matched_os"]), 2)

    def test_wrong_sha_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            (dist / "cajonera-linux-x86_64.bin").write_bytes(b"linux")
            (dist / "cajonera-windows-x86_64.bin").write_bytes(b"win")

            def fake_api(endpoint):
                if endpoint.endswith("/jobs?per_page=100"):
                    return self._base_jobs()
                return self._base_run(head_sha="deadbeef")

            with self.assertRaisesRegex(ValueError, "sha"):
                rp.verify_candidate_evidence(
                    "javicordero/cajonera",
                    "42",
                    "abc123",
                    "cajonera",
                    ["ubuntu-22.04", "windows-latest"],
                    dist,
                    api_fn=fake_api,
                )

    def test_wrong_runner_os_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            (dist / "cajonera-linux-x86_64.bin").write_bytes(b"linux")
            (dist / "cajonera-windows-x86_64.bin").write_bytes(b"win")

            def fake_api(endpoint):
                if endpoint.endswith("/jobs?per_page=100"):
                    data = self._base_jobs()
                    data["jobs"][0]["labels"] = ["ubuntu-24.04"]
                    return data
                return self._base_run()

            with self.assertRaisesRegex(ValueError, "ubuntu-22.04"):
                rp.verify_candidate_evidence(
                    "javicordero/cajonera",
                    "42",
                    "abc123",
                    "cajonera",
                    ["ubuntu-22.04", "windows-latest"],
                    dist,
                    api_fn=fake_api,
                )

    def test_retry_attempt_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            (dist / "cajonera-linux-x86_64.bin").write_bytes(b"linux")
            (dist / "cajonera-windows-x86_64.bin").write_bytes(b"win")

            def fake_api(endpoint):
                if endpoint.endswith("/jobs?per_page=100"):
                    return self._base_jobs()
                return self._base_run(run_attempt=2)

            with self.assertRaisesRegex(ValueError, "attempt"):
                rp.verify_candidate_evidence(
                    "javicordero/cajonera",
                    "42",
                    "abc123",
                    "cajonera",
                    ["ubuntu-22.04", "windows-latest"],
                    dist,
                    api_fn=fake_api,
                )

    def test_multiple_jobs_on_same_macos_runner_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp)
            (dist / "cajonera-linux-x86_64.bin").write_bytes(b"linux")
            (dist / "cajonera-windows-x86_64.bin").write_bytes(b"win")

            def fake_api(endpoint):
                if endpoint.endswith("/jobs?per_page=100"):
                    data = self._base_jobs()
                    data["jobs"].extend([
                        {
                            "name": "macos / build (macos-arm64)",
                            "status": "completed",
                            "conclusion": "success",
                            "run_attempt": 1,
                            "labels": ["macos-15-intel"],
                        },
                        {
                            "name": "macos / build (macos-x86_64)",
                            "status": "completed",
                            "conclusion": "success",
                            "run_attempt": 1,
                            "labels": ["macos-15-intel"],
                        },
                    ])
                    return data
                return self._base_run()

            res = rp.verify_candidate_evidence(
                "javicordero/cajonera",
                "42",
                "abc123",
                "cajonera",
                ["ubuntu-22.04", "windows-latest", "macos-15-intel", "macos-15-intel"],
                dist,
                api_fn=fake_api,
            )
            self.assertEqual(
                res["matched_os"]["macos-15-intel"],
                ["macos / build (macos-arm64)", "macos / build (macos-x86_64)"],
            )

            def duplicate_arch(path):
                data = fake_api(path)
                if "jobs" in data:
                    data["jobs"][-1]["name"] = data["jobs"][-2]["name"]
                return data

            with self.assertRaisesRegex(ValueError, "distinct macOS"):
                rp.verify_candidate_evidence(
                    "javicordero/cajonera", "42", "abc123", "cajonera",
                    ["macos-15-intel", "macos-15-intel"], dist, api_fn=duplicate_arch,
                )

    def test_macos_workflow_listed_in_warm_triggers(self):
        self.assertIn(".github/workflows/macos-package.yml", rp.WORKFLOW_FILES)


if __name__ == "__main__":
    unittest.main()
