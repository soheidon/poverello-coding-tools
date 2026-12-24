#!/usr/bin/env python3
"""Unit tests for macOS/POSIX support in plan_cas_helper.py and codex_review_dispatcher.py."""

from __future__ import annotations

import importlib.util
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parents[1]
SCRIPTS_DIR = REPO_ROOT / "gui" / "src-tauri" / "resources" / "codex-skills" / "pov-plan-only" / "scripts"


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, str(path))
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


cas_helper = _load_module("plan_cas_helper", SCRIPTS_DIR / "plan_cas_helper.py")
dispatcher = _load_module("codex_review_dispatcher", SCRIPTS_DIR / "codex_review_dispatcher.py")


class PlanCasHelperRegistryTests(unittest.TestCase):
    def test_override_wins(self) -> None:
        with mock.patch.dict(os.environ, {"POVERELLO_REGISTRY_PATH": "/tmp/custom-reg.json"}, clear=False):
            self.assertEqual(cas_helper.registry_path(), "/tmp/custom-reg.json")

    def test_macos_uses_library_application_support(self) -> None:
        env = {"HOME": "/Users/alice"}
        with mock.patch.dict(os.environ, env, clear=True), \
             mock.patch.object(cas_helper.os, "name", "posix"), \
             mock.patch.object(cas_helper.sys, "platform", "darwin"):
            self.assertEqual(
                cas_helper.registry_path(),
                "/Users/alice/Library/Application Support/Poverello/project-registry.json",
            )

    def test_linux_uses_xdg_or_home_config(self) -> None:
        with mock.patch.dict(os.environ, {"HOME": "/home/bob", "XDG_CONFIG_HOME": "/xdg"}, clear=True), \
             mock.patch.object(cas_helper.os, "name", "posix"), \
             mock.patch.object(cas_helper.sys, "platform", "linux"):
            self.assertEqual(
                cas_helper.registry_path(),
                "/xdg/Poverello/project-registry.json",
            )
        with mock.patch.dict(os.environ, {"HOME": "/home/bob"}, clear=True), \
             mock.patch.object(cas_helper.os, "name", "posix"), \
             mock.patch.object(cas_helper.sys, "platform", "linux"):
            self.assertEqual(
                cas_helper.registry_path(),
                "/home/bob/.config/Poverello/project-registry.json",
            )


class CodexReviewDispatcherTests(unittest.TestCase):
    def test_validate_snapshot_dir_rejects_symlinks(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            real_dir = Path(tmp) / "real"
            real_dir.mkdir()
            (real_dir / "file.txt").write_text("ok", encoding="utf-8")
            self.assertEqual(dispatcher.validate_snapshot_dir(str(real_dir)), str(real_dir))

            root_link = Path(tmp) / "link"
            root_link.symlink_to(real_dir)
            with self.assertRaises(ValueError):
                dispatcher.validate_snapshot_dir(str(root_link))

            nested_link = real_dir / "nested-link"
            nested_link.symlink_to(real_dir / "file.txt")
            with self.assertRaises(ValueError):
                dispatcher.validate_snapshot_dir(str(real_dir))

    def test_validate_reviewers_rejects_codex_and_deduplicates(self) -> None:
        with self.assertRaises(ValueError):
            dispatcher.validate_reviewers(["codex"])
        with self.assertRaises(ValueError):
            dispatcher.validate_reviewers(["unknown_rev"])
        self.assertEqual(
            dispatcher.validate_reviewers(["gemini,deepseek", "GEMINI", "antigravity_cli"]),
            ["gemini", "deepseek", "antigravity_cli"],
        )

    def test_resolve_agy_exe_prefers_home_local_bin_and_rejects_symlink(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "home"
            local_bin = home / ".local" / "bin"
            local_bin.mkdir(parents=True)
            agy = local_bin / "agy"
            agy.write_text("#!/bin/sh\n", encoding="utf-8")
            agy.chmod(0o755)
            self.assertEqual(dispatcher.resolve_agy_exe(str(home), ""), str(agy))

            # Replace with symlink -> must be rejected
            target = Path(tmp) / "real-agy"
            target.write_text("#!/bin/sh\n", encoding="utf-8")
            target.chmod(0o755)
            agy.unlink()
            agy.symlink_to(target)
            self.assertIsNone(dispatcher.resolve_agy_exe(str(home), ""))

    def test_run_posix_process_group_caps_stdout_and_discards_stderr(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            res = dispatcher.run_posix_process_group(
                [
                    sys.executable,
                    "-c",
                    "import sys; sys.stdout.write('A' * 2048); sys.stderr.write('secret-reasoning')",
                ],
                cwd=tmp,
                timeout_seconds=5,
                max_stdout_bytes=128,
            )
            self.assertEqual(res["exit_code"], 0)
            self.assertEqual(len(res["stdout"]), 128)
            self.assertTrue(res["is_truncated"])
            self.assertTrue(res["has_stderr"])
            self.assertTrue(res["descendants_verified_exited"])
            self.assertNotIn("secret-reasoning", json.dumps(res))

    def test_run_posix_process_group_timeout_kills_process_group(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            res = dispatcher.run_posix_process_group(
                [
                    sys.executable,
                    "-c",
                    "import subprocess, sys, time; subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)']); time.sleep(30)",
                ],
                cwd=tmp,
                timeout_seconds=0.5,
            )
            self.assertTrue(res["timed_out"])
            self.assertEqual(res["exit_code"], -1)
            self.assertTrue(res["descendants_verified_exited"])

    def test_run_posix_process_group_cleans_up_descendant_after_parent_exit(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            res = dispatcher.run_posix_process_group(
                [
                    sys.executable,
                    "-c",
                    "import subprocess, sys; subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)']); print('done')",
                ],
                cwd=tmp,
                timeout_seconds=5,
            )
            self.assertFalse(res["timed_out"])
            self.assertEqual(res["exit_code"], 0)
            self.assertIn("done", res["stdout"])
            self.assertTrue(res["descendants_verified_exited"])

    def test_dispatcher_copies_are_identical(self) -> None:
        skills_root = REPO_ROOT / "gui" / "src-tauri" / "resources" / "codex-skills"
        base = (skills_root / "pov-plan-only" / "scripts" / "codex_review_dispatcher.py").read_bytes()
        for skill in ("pov-build-review", "pov-full-cycle"):
            copy = (skills_root / skill / "scripts" / "codex_review_dispatcher.py").read_bytes()
            self.assertEqual(base, copy, f"{skill} dispatcher copy diverged")

    def test_unavailable_reviewers_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            for rid in ("gemini", "deepseek", "antigravity_cli"):
                r = dispatcher.dispatch_single_reviewer(rid, tmp, 5)
                self.assertEqual(r["status"], "UNAVAILABLE")
                self.assertEqual(r["exit_code"], -1)
                self.assertEqual(r["stdout"], "")


if __name__ == "__main__":
    unittest.main()
