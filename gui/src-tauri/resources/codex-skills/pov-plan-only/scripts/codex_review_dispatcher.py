#!/usr/bin/env python3
"""Poverello Codex Workflow Skills - POSIX (macOS / Linux) Multi-Reviewer Dispatcher.

Fail-closed counterpart to codex-review-dispatcher.ps1 for non-Windows hosts.
Uses only the Python 3 standard library:
- Rejects missing snapshot directories and any symbolic link (root or nested).
- Rejects 'codex' as an external reviewer (Codex is the working agent).
- Enforces POSIX process-group isolation (start_new_session=True) and bounded
  SIGTERM -> SIGKILL process-group termination on timeout.
- Caps stdout at 1 MiB and discards stderr reasoning text (exposing only has_stderr).
- Reports UNAVAILABLE (fail-closed, no hidden fallback) for reviewers whose
  read-only sandbox cannot be statically verified on this OS.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import signal
import stat
import subprocess
import sys
import threading
import time
from typing import Any

MAX_CAPTURE_BYTES = 1024 * 1024  # 1 MiB
TERM_GRACE_SECONDS = 2.0
VALID_REVIEWER_IDS = ("gemini", "deepseek", "antigravity_cli")
PATH_CANDIDATE_LIMIT = 128
MAX_PARALLEL_REVIEWERS = 2


def _emit_error(message: str, exit_code: int = 1) -> None:
    payload = {"error": message, "results": []}
    sys.stdout.write(json.dumps(payload, ensure_ascii=True) + "\n")
    sys.exit(exit_code)


def validate_snapshot_dir(snapshot_dir: str) -> str:
    """Validate that snapshot_dir exists, is a real directory, and contains no symlinks."""
    if not snapshot_dir or not os.path.lexists(snapshot_dir):
        raise ValueError(f"Snapshot directory does not exist or is not a directory: {snapshot_dir}")
    if os.path.islink(snapshot_dir):
        raise ValueError(f"Snapshot directory is a symbolic link: {snapshot_dir}")
    st = os.lstat(snapshot_dir)
    if not stat.S_ISDIR(st.st_mode):
        raise ValueError(f"Snapshot directory does not exist or is not a directory: {snapshot_dir}")

    for root, dirs, files in os.walk(snapshot_dir, followlinks=False):
        for name in dirs + files:
            candidate = os.path.join(root, name)
            if os.path.islink(candidate):
                raise ValueError(f"Snapshot directory contains symbolic link: {candidate}")
    return snapshot_dir


def validate_reviewers(raw_reviewers: list[str]) -> list[str]:
    """Validate and deduplicate external reviewer IDs."""
    result: list[str] = []
    seen: set[str] = set()
    for item in raw_reviewers:
        for token in item.split(","):
            clean = token.strip().lower()
            if not clean or clean == "@()":
                continue
            if clean == "codex":
                raise ValueError(
                    "Invalid reviewer ID: 'codex'. Codex is the working agent and cannot be dispatched as an external reviewer."
                )
            if clean not in VALID_REVIEWER_IDS:
                raise ValueError(f"Unsupported reviewer ID: '{clean}'")
            if clean not in seen:
                seen.add(clean)
                result.append(clean)
    return result


def validate_regular_non_symlink_file(path: str | None) -> str | None:
    if not path or not os.path.lexists(path):
        return None
    if os.path.islink(path):
        return None
    try:
        st = os.lstat(path)
    except OSError:
        return None
    if not stat.S_ISREG(st.st_mode):
        return None
    return path


def resolve_agy_exe(home_dir: str | None = None, path_var: str | None = None) -> str | None:
    """Resolve non-symlink 'agy' from $HOME/.local/bin/agy first, then PATH."""
    exe_name = "agy.exe" if os.name == "nt" else "agy"
    home = home_dir if home_dir is not None else os.environ.get("HOME", "")
    if home:
        default_candidate = os.path.join(home, ".local", "bin", exe_name)
        valid = validate_regular_non_symlink_file(default_candidate)
        if valid:
            return valid

    raw_path = path_var if path_var is not None else os.environ.get("PATH", "")
    if not raw_path:
        return None
    for directory in raw_path.split(os.pathsep)[:PATH_CANDIDATE_LIMIT]:
        if not directory:
            continue
        candidate = os.path.join(directory, exe_name)
        valid = validate_regular_non_symlink_file(candidate)
        if valid:
            return valid
    return None


def _kill_process_group(pgid: int, leader_proc: subprocess.Popen[bytes] | None = None) -> bool:
    """Terminate a POSIX process group with SIGTERM, then SIGKILL after grace.

    Reaps `leader_proc` while polling so the zombie leader does not keep
    `os.killpg(pgid, 0)` alive on macOS/POSIX.
    """
    try:
        os.killpg(pgid, signal.SIGTERM)
    except ProcessLookupError:
        if leader_proc is not None and leader_proc.poll() is None:
            try:
                leader_proc.wait(timeout=0.5)
            except subprocess.TimeoutExpired:
                return False
        return True
    except OSError:
        return False

    deadline = time.monotonic() + TERM_GRACE_SECONDS
    while time.monotonic() < deadline:
        if leader_proc is not None and leader_proc.poll() is None:
            try:
                leader_proc.wait(timeout=0.05)
            except subprocess.TimeoutExpired:
                pass
        try:
            os.killpg(pgid, 0)
        except ProcessLookupError:
            return True
        except OSError:
            return False
        time.sleep(0.05)

    try:
        os.killpg(pgid, signal.SIGKILL)
    except ProcessLookupError:
        if leader_proc is not None and leader_proc.poll() is None:
            try:
                leader_proc.wait(timeout=0.5)
            except subprocess.TimeoutExpired:
                return False
        return True
    except OSError:
        return False

    kill_deadline = time.monotonic() + 1.0
    while time.monotonic() < kill_deadline:
        if leader_proc is not None and leader_proc.poll() is None:
            try:
                leader_proc.wait(timeout=0.05)
            except subprocess.TimeoutExpired:
                pass
        try:
            os.killpg(pgid, 0)
        except ProcessLookupError:
            return True
        except OSError:
            return False
        time.sleep(0.05)
    return False


def _drain_stdout_capped(stream: Any, max_bytes: int, result_box: dict[str, Any]) -> None:
    chunks: list[bytes] = []
    total = 0
    truncated = False
    try:
        while True:
            chunk = stream.read(8192)
            if not chunk:
                break
            if total < max_bytes:
                remaining = max_bytes - total
                chunks.append(chunk[:remaining])
                if len(chunk) > remaining:
                    truncated = True
            else:
                truncated = True
            total += len(chunk)
    finally:
        result_box["data"] = b"".join(chunks)
        result_box["is_truncated"] = truncated


def _drain_stderr_discard(stream: Any, result_box: dict[str, Any]) -> None:
    has_stderr = False
    try:
        while True:
            chunk = stream.read(8192)
            if not chunk:
                break
            if chunk.strip():
                has_stderr = True
    finally:
        result_box["has_stderr"] = has_stderr


def run_posix_process_group(
    cmd: list[str],
    cwd: str,
    timeout_seconds: float,
    stdin_bytes: bytes | None = None,
    max_stdout_bytes: int = MAX_CAPTURE_BYTES,
    env: dict[str, str] | None = None,
) -> dict[str, Any]:
    """Run a command inside a dedicated POSIX process group with bounded cleanup."""
    if os.name == "nt":
        raise RuntimeError("codex_review_dispatcher.py requires a POSIX host; use codex-review-dispatcher.ps1 on Windows.")

    proc = subprocess.Popen(
        cmd,
        cwd=cwd,
        env=env,
        stdin=subprocess.PIPE if stdin_bytes is not None else subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        start_new_session=True,
        close_fds=True,
    )
    pgid = proc.pid

    stdout_box: dict[str, Any] = {"data": b"", "is_truncated": False}
    stderr_box: dict[str, Any] = {"has_stderr": False}

    t_out = threading.Thread(
        target=_drain_stdout_capped,
        args=(proc.stdout, max_stdout_bytes, stdout_box),
        daemon=True,
    )
    t_err = threading.Thread(
        target=_drain_stderr_discard,
        args=(proc.stderr, stderr_box),
        daemon=True,
    )
    t_out.start()
    t_err.start()

    if stdin_bytes is not None and proc.stdin is not None:
        try:
            proc.stdin.write(stdin_bytes)
            proc.stdin.close()
        except BrokenPipeError:
            pass

    timed_out = False
    descendants_verified_exited = True
    error_message = ""
    exit_code: int

    try:
        exit_code = proc.wait(timeout=max(0.1, float(timeout_seconds)))
        # Ensure no lingering descendant holds pipes open in this group.
        descendants_verified_exited = _kill_process_group(pgid, proc)
    except subprocess.TimeoutExpired:
        timed_out = True
        descendants_verified_exited = _kill_process_group(pgid, proc)
        if proc.poll() is None:
            try:
                proc.wait(timeout=1.0)
            except subprocess.TimeoutExpired:
                descendants_verified_exited = False
        exit_code = -1
        error_message = f"Execution timed out after {timeout_seconds} seconds"

    t_out.join(timeout=1.0)
    t_err.join(timeout=1.0)
    for pipe in (proc.stdout, proc.stderr, proc.stdin):
        if pipe is not None:
            try:
                pipe.close()
            except OSError:
                pass

    if not descendants_verified_exited and not error_message:
        exit_code = -1
        error_message = "Descendant process termination was not verified"

    stdout_text = stdout_box["data"].decode("utf-8", errors="replace")
    return {
        "exit_code": exit_code,
        "stdout": stdout_text,
        "has_stderr": bool(stderr_box["has_stderr"]),
        "timed_out": timed_out,
        "is_truncated": bool(stdout_box["is_truncated"]),
        "descendants_verified_exited": descendants_verified_exited,
        "error": error_message,
    }


def _unavailable_result(reviewer_id: str, reason: str) -> dict[str, Any]:
    return {
        "reviewer": reviewer_id,
        "status": "UNAVAILABLE",
        "exit_code": -1,
        "stdout": "",
        "has_stderr": False,
        "timed_out": False,
        "is_truncated": False,
        "descendants_verified_exited": True,
        "error": reason,
    }


def dispatch_single_reviewer(
    reviewer_id: str,
    snapshot_dir: str,
    timeout_seconds: int,
) -> dict[str, Any]:
    """Fail-closed per-reviewer dispatch on POSIX hosts.

    Read-only OS sandbox enforcement for external reviewers (gemini, deepseek,
    antigravity_cli) is not yet verified on macOS/Linux. Return UNAVAILABLE
    without spawning an unsandboxed reviewer or falling back silently.
    """
    _ = (snapshot_dir, timeout_seconds)
    if reviewer_id == "antigravity_cli":
        agy = resolve_agy_exe()
        if not agy:
            return _unavailable_result(
                reviewer_id,
                "agy was not found at $HOME/.local/bin/agy or in PATH (non-symlink regular file required).",
            )
        return _unavailable_result(
            reviewer_id,
            f"Found {agy}, but read-only sandbox verification for antigravity_cli is not yet enabled on POSIX/macOS.",
        )
    if reviewer_id == "gemini":
        return _unavailable_result(
            reviewer_id,
            "Read-only sandbox enforcement for gemini is not verified on POSIX/macOS; refusing unsandboxed dispatch.",
        )
    if reviewer_id == "deepseek":
        return _unavailable_result(
            reviewer_id,
            "Read-only sandbox enforcement for deepseek is not verified on POSIX/macOS; refusing unsandboxed dispatch.",
        )
    return _unavailable_result(reviewer_id, f"Unsupported reviewer ID: '{reviewer_id}'")


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Poverello Codex Workflow Skills - POSIX Multi-Reviewer Dispatcher"
    )
    parser.add_argument("--snapshot-dir", required=True)
    parser.add_argument("--target-digest", default="")
    parser.add_argument("--reviewers", nargs="*", default=[])
    parser.add_argument("--timeout-seconds", type=int, default=300)
    parser.add_argument(
        "--review-prompt",
        default="Review the plan and implementation in this workspace against approved specifications. Do not modify files or execute stateful commands.",
    )
    parser.add_argument("--settings-file", default="")
    parser.add_argument("--deepseek-model", default="deepseek-flash")
    parser.add_argument("--deepseek-effort", default="high")
    parser.add_argument("--gemini-model", default="")
    parser.add_argument("--antigravity-cli-model", default="")
    parser.add_argument("--antigravity-cli-effort", default="")
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    try:
        snapshot_dir = validate_snapshot_dir(args.snapshot_dir)
        reviewers = validate_reviewers(args.reviewers)
    except ValueError as exc:
        _emit_error(str(exc), exit_code=1)
        return 1

    results: list[dict[str, Any]] = []
    if reviewers:
        max_workers = min(MAX_PARALLEL_REVIEWERS, len(reviewers))
        with concurrent.futures.ThreadPoolExecutor(max_workers=max_workers) as executor:
            futures = {
                executor.submit(
                    dispatch_single_reviewer,
                    reviewer_id,
                    snapshot_dir,
                    args.timeout_seconds,
                ): reviewer_id
                for reviewer_id in reviewers
            }
            for future in concurrent.futures.as_completed(futures):
                results.append(future.result())

    # Preserve input order deterministically.
    order = {rid: idx for idx, rid in enumerate(reviewers)}
    results.sort(key=lambda item: order.get(item.get("reviewer", ""), 999))

    output = {
        "snapshot_dir": snapshot_dir,
        "target_digest": args.target_digest,
        "results": results,
    }
    sys.stdout.write(json.dumps(output, ensure_ascii=True) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
