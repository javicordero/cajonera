"""Helpers for release cache filtering, warm/release coordination, metrics, and candidate verification.

Standalone script using Python 3.11+ stdlib and GitHub CLI (`gh`).
No external services or third-party Python packages are required.
"""
from __future__ import annotations

import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
try:
    import tomllib
except ModuleNotFoundError:  # Python 3.10 (e.g. ubuntu-22.04 system python3)
    tomllib = None

ACTIVE_STATUSES = {"queued", "in_progress", "waiting", "pending", "requested"}
ZERO_SHA = "0" * 40
TOOLCHAIN_FILES = {"rust-toolchain.toml", "rust-toolchain"}
WORKFLOW_FILES = {
    ".github/workflows/release-cache.yml",
    ".github/workflows/release.yml",
    ".github/workflows/macos-package.yml",
    ".github/scripts/release_pipeline.py",
}


def append_output(path: str | None, values: dict[str, str]) -> None:
    if not path:
        return
    with open(path, "a", encoding="utf-8") as handle:
        for key, value in values.items():
            handle.write(f"{key}={value}\n")


def append_summary(path: str | None, markdown: str) -> None:
    if not path:
        return
    with open(path, "a", encoding="utf-8") as handle:
        handle.write(markdown.rstrip() + "\n\n")


def git_output(args: list[str], cwd: Path | None = None) -> str:
    return subprocess.check_output(
        ["git", *args],
        cwd=cwd,
        text=True,
        encoding="utf-8",
        errors="replace",
    )


def git_show(rev: str, path: str, cwd: Path | None = None) -> str | None:
    proc = subprocess.run(
        ["git", "show", f"{rev}:{path}"],
        cwd=cwd,
        text=True,
        encoding="utf-8",
        errors="replace",
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    )
    if proc.returncode != 0:
        return None
    return proc.stdout


def commit_exists(rev: str, cwd: Path | None = None) -> bool:
    if not rev or rev == ZERO_SHA or not re.fullmatch(r"[0-9a-fA-F]{7,40}", rev):
        return False
    proc = subprocess.run(
        ["git", "cat-file", "-e", f"{rev}^{{commit}}"],
        cwd=cwd,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    return proc.returncode == 0


def normalize_dep_entry(entry: str, local_versions: dict[str, str]) -> str:
    # External dependencies with source suffixes are never normalized.
    if " (" in entry:
        return entry
    parts = entry.split()
    if len(parts) == 2:
        name, ver = parts
        if name in local_versions and local_versions[name] == ver:
            return name
    return entry


def canonical_json(value: object) -> str:
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def classify_lockfile_change(old_text: str | None, new_text: str | None) -> tuple[bool, str]:
    """Return (should_warm, reason) comparing two Cargo.lock texts."""
    if old_text is None or new_text is None:
        return True, "lockfile-added-or-removed"
    if tomllib is None:
        return True, "tomllib-unavailable"
    try:
        old_data = tomllib.loads(old_text)
        new_data = tomllib.loads(new_text)
    except tomllib.TOMLDecodeError:
        return True, "lockfile-parse-error"

    old_meta = {k: v for k, v in old_data.items() if k != "package"}
    new_meta = {k: v for k, v in new_data.items() if k != "package"}
    if canonical_json(old_meta) != canonical_json(new_meta):
        return True, "lockfile-metadata-changed"

    old_pkgs = old_data.get("package", [])
    new_pkgs = new_data.get("package", [])
    if not isinstance(old_pkgs, list) or not isinstance(new_pkgs, list):
        return True, "lockfile-invalid-packages"

    old_ext: list[str] = []
    new_ext: list[str] = []
    old_local: dict[str, dict] = {}
    new_local: dict[str, dict] = {}

    for pkg in old_pkgs:
        if "source" in pkg:
            old_ext.append(canonical_json(pkg))
        else:
            name = pkg.get("name")
            if not isinstance(name, str) or name in old_local:
                return True, "duplicate-or-invalid-local-package"
            old_local[name] = pkg

    for pkg in new_pkgs:
        if "source" in pkg:
            new_ext.append(canonical_json(pkg))
        else:
            name = pkg.get("name")
            if not isinstance(name, str) or name in new_local:
                return True, "duplicate-or-invalid-local-package"
            new_local[name] = pkg

    if Counter(old_ext) != Counter(new_ext):
        return True, "external-deps-changed"

    if set(old_local.keys()) != set(new_local.keys()):
        return True, "local-package-set-changed"

    old_versions = {name: str(pkg.get("version", "")) for name, pkg in old_local.items()}
    new_versions = {name: str(pkg.get("version", "")) for name, pkg in new_local.items()}

    local_version_changed = False
    for name in sorted(old_local):
        o = old_local[name]
        n = new_local[name]
        if o.get("version") != n.get("version"):
            local_version_changed = True
        o_rest = {k: v for k, v in o.items() if k not in ("version", "dependencies")}
        n_rest = {k: v for k, v in n.items() if k not in ("version", "dependencies")}
        if canonical_json(o_rest) != canonical_json(n_rest):
            return True, f"local-metadata-changed:{name}"
        o_deps = sorted(normalize_dep_entry(str(d), old_versions) for d in o.get("dependencies", []))
        n_deps = sorted(normalize_dep_entry(str(d), new_versions) for d in n.get("dependencies", []))
        if o_deps != n_deps:
            return True, f"local-deps-changed:{name}"

    if local_version_changed:
        return False, "local-version-only"
    return False, "no-effective-lockfile-change"


def toolchain_changed(path: str, old_text: str | None, new_text: str | None) -> bool:
    if old_text is None or new_text is None:
        return True
    if path.endswith(".toml"):
        if tomllib is None:
            return True
        try:
            return canonical_json(tomllib.loads(old_text)) != canonical_json(tomllib.loads(new_text))
        except tomllib.TOMLDecodeError:
            return True
    old_lines = [line.strip() for line in old_text.splitlines() if line.strip() and not line.strip().startswith("#")]
    new_lines = [line.strip() for line in new_text.splitlines() if line.strip() and not line.strip().startswith("#")]
    return old_lines != new_lines


def release_profile_lines(manifest: str) -> list[str]:
    """Return the [profile.release] tables without blank or comment lines.

    Read as text: the release job on ubuntu-22.04 has no tomllib.
    """
    lines: list[str] = []
    in_release = False
    for raw in manifest.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("["):
            in_release = re.match(r"\[profile\.release[\].]", line) is not None
        if in_release:
            lines.append(line)
    return lines


def release_profile_changed(old_text: str | None, new_text: str | None) -> bool:
    if old_text is None or new_text is None:
        return True
    return release_profile_lines(old_text) != release_profile_lines(new_text)


def detect_warm(event_name: str, before: str, after: str, cwd: Path | None = None) -> tuple[bool, str, list[str]]:
    if event_name != "push":
        return True, f"event:{event_name or 'manual'}", []
    if not commit_exists(before, cwd) or not commit_exists(after, cwd):
        return True, "missing-commit-history", []

    diff_raw = git_output(["diff", "--name-only", before, after], cwd)
    changed_files = [line.strip() for line in diff_raw.splitlines() if line.strip()]

    relevant_toolchain = [f for f in changed_files if f in TOOLCHAIN_FILES]
    for path in relevant_toolchain:
        if toolchain_changed(path, git_show(before, path, cwd), git_show(after, path, cwd)):
            return True, f"toolchain-changed:{path}", changed_files

    relevant_workflows = [f for f in changed_files if f in WORKFLOW_FILES]
    if relevant_workflows:
        return True, f"workflow-changed:{relevant_workflows[0]}", changed_files

    # Before Cargo.lock, whose version-only bumps return early.
    if "Cargo.toml" in changed_files and release_profile_changed(
        git_show(before, "Cargo.toml", cwd),
        git_show(after, "Cargo.toml", cwd),
    ):
        return True, "release-profile-changed", changed_files

    for path in changed_files:
        if path.endswith("/Cargo.toml") or path in (".cargo/config", ".cargo/config.toml"):
            return True, f"cargo-input-changed:{path}", changed_files
    if "Cargo.toml" in changed_files:
        old = git_show(before, "Cargo.toml", cwd)
        new = git_show(after, "Cargo.toml", cwd)
        if not old or not new or tomllib is None or manifest_inputs(old) != manifest_inputs(new):
            return True, "workspace-inputs-changed", changed_files

    if "Cargo.lock" in changed_files:
        should_warm, reason = classify_lockfile_change(
            git_show(before, "Cargo.lock", cwd),
            git_show(after, "Cargo.lock", cwd),
        )
        return should_warm, reason, changed_files

    return False, "no-relevant-changes", changed_files


def gh_api(endpoint: str) -> dict:
    raw = subprocess.check_output(["gh", "api", endpoint], text=True, encoding="utf-8")
    return json.loads(raw)


def active_runs_for_workflow(repo: str, workflow_file: str, api_fn=gh_api) -> list[dict]:
    data = api_fn(f"repos/{repo}/actions/workflows/{workflow_file}/runs?per_page=30")
    runs = data.get("workflow_runs", [])
    return [r for r in runs if r.get("status") in ACTIVE_STATUSES]


def active_warm_matches_os(
    repo: str,
    run: dict,
    target_os: str | None,
    api_fn=gh_api,
) -> bool:
    if not target_os:
        return True
    if run.get("status") in {"queued", "waiting", "pending", "requested"}:
        return True
    run_id = run.get("id")
    if not run_id:
        return True
    jobs_data = api_fn(f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100")
    jobs = jobs_data.get("jobs", [])
    if not jobs:
        return True
    saw_os_job = False
    for job in jobs:
        name = str(job.get("name", ""))
        labels = [str(l) for l in job.get("labels", [])]
        status = job.get("status")
        if name == "detect" and status in ACTIVE_STATUSES:
            return True
        if target_os in labels or target_os in name:
            saw_os_job = True
            if status in ACTIVE_STATUSES:
                return True
    if not saw_os_job:
        # If detect already completed and skipped warm, don't wait.
        detect_jobs = [j for j in jobs if j.get("name") == "detect"]
        if detect_jobs and all(j.get("status") == "completed" for j in detect_jobs):
            return False
        return True
    return False


def manifest_inputs(text: str) -> dict:
    data = tomllib.loads(text)
    for section in (data.get("package", {}), data.get("workspace", {}).get("package", {})):
        for field in ("version", "license", "description", "authors", "repository", "homepage"):
            section.pop(field, None)
    return data


def macos_deps_key(root: Path, compiler: str, sdk: str, flags: str) -> str:
    """Key the dependency cache independently of local package versions and metadata."""
    lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
    local = {pkg["name"]: pkg["version"] for pkg in lock["package"] if "source" not in pkg}
    for pkg in lock["package"]:
        if "source" not in pkg:
            pkg.pop("version")
            pkg["dependencies"] = sorted(normalize_dep_entry(item, local)
                                         for item in pkg.get("dependencies", []))
    files = [root / "Cargo.toml", *root.glob("crates/*/Cargo.toml"), *root.glob("vendor/*/Cargo.toml")]
    manifests = {p.relative_to(root).as_posix(): manifest_inputs(p.read_text(encoding="utf-8"))
                 for p in files}
    configs = {f: (root / f).read_text(encoding="utf-8")
               for f in (*TOOLCHAIN_FILES, ".cargo/config", ".cargo/config.toml") if (root / f).is_file()}
    inputs = [compiler, sdk, flags, configs, manifests, lock]
    return "-deps-" + hashlib.sha256(canonical_json(inputs).encode()).hexdigest()[:24]


def cmd_profile_key(args: argparse.Namespace) -> int:
    """Export the release profile hash for rust-cache to add to its key.

    rust-cache hashes RUST* variables and the manifests of workspace members,
    but not the virtual root manifest, where the profile lives.
    """
    profile = "\n".join(release_profile_lines(Path(args.manifest).read_text(encoding="utf-8")))
    key = hashlib.sha256(profile.encode("utf-8")).hexdigest()[:16]
    append_output(os.environ.get("GITHUB_ENV"), {"RUST_CACHE_RELEASE_PROFILE": key})
    print(f"RUST_CACHE_RELEASE_PROFILE={key}")
    if os.environ.get("RUNNER_OS") == "macOS":
        compiler = subprocess.check_output(["rustc", "-vV"], text=True).strip()
        sdk = subprocess.check_output(["xcrun", "--show-sdk-version"], text=True).strip()
        suffix = macos_deps_key(Path.cwd(), compiler, sdk, os.environ.get("RUSTFLAGS", ""))
        append_output(os.environ["GITHUB_ENV"], {"MACOS_DEPS_KEY": suffix})
        print(f"MACOS_DEPS_KEY={suffix}")
    return 0


def cmd_detect_warm(args: argparse.Namespace) -> int:
    env = os.environ
    event = args.event or env.get("GITHUB_EVENT_NAME", "")
    before = args.before if args.before is not None else env.get("GITHUB_EVENT_BEFORE", "")
    after = args.after if args.after is not None else env.get("GITHUB_SHA", "HEAD")
    should_warm, reason, changed = detect_warm(event, before, after)
    flag = "true" if should_warm else "false"
    append_output(env.get("GITHUB_OUTPUT"), {"should_warm": flag, "reason": reason})
    payload = {
        "event": event,
        "before": before,
        "after": after,
        "should_warm": should_warm,
        "reason": reason,
        "changed_files": changed,
    }
    print(json.dumps(payload))
    append_summary(
        env.get("GITHUB_STEP_SUMMARY"),
        f"### Release cache detection\n\n- **should_warm:** `{flag}`\n- **reason:** `{reason}`\n",
    )
    return 0


def cmd_guard_warm(args: argparse.Namespace) -> int:
    env = os.environ
    repo = args.repo or env["GITHUB_REPOSITORY"]
    try:
        active = active_runs_for_workflow(repo, args.workflow)
    except (subprocess.SubprocessError, OSError, json.JSONDecodeError) as exc:
        print(f"warning: could not query active {args.workflow} runs ({exc}); proceeding", file=sys.stderr)
        append_output(env.get("GITHUB_OUTPUT"), {"proceed": "true", "reason": "api-error-fail-open"})
        append_summary(
            env.get("GITHUB_STEP_SUMMARY"),
            f"### Warm guard\n\n- **proceed:** `true`\n- **reason:** `api-error-fail-open` ({exc})\n",
        )
        return 0

    if active:
        ids = [str(r.get("id")) for r in active]
        reason = f"release-active:{','.join(ids)}"
        print(json.dumps({"proceed": False, "reason": reason, "active_runs": ids}))
        append_output(env.get("GITHUB_OUTPUT"), {"proceed": "false", "reason": "release-active"})
        append_summary(
            env.get("GITHUB_STEP_SUMMARY"),
            f"### Warm guard\n\n- **proceed:** `false` (skipped to avoid contending with or displacing releases)\n"
            f"- **active runs:** `{', '.join(ids)}`\n",
        )
        return 0

    print(json.dumps({"proceed": True, "reason": "clear"}))
    append_output(env.get("GITHUB_OUTPUT"), {"proceed": "true", "reason": "clear"})
    append_summary(env.get("GITHUB_STEP_SUMMARY"), "### Warm guard\n\n- **proceed:** `true` (`clear`)\n")
    return 0


def cmd_wait_for_warm(args: argparse.Namespace) -> int:
    env = os.environ
    repo = args.repo or env["GITHUB_REPOSITORY"]
    started = time.monotonic()
    deadline = started + max(0, args.max_wait)
    status = "clear"
    waited_runs: list[str] = []

    while True:
        try:
            active = active_runs_for_workflow(repo, args.workflow)
            blocking = [r for r in active if active_warm_matches_os(repo, r, args.os)]
        except (subprocess.SubprocessError, OSError, json.JSONDecodeError) as exc:
            print(f"warning: could not query {args.workflow} ({exc}); continuing without waiting", file=sys.stderr)
            status = "api-error-fail-open"
            break

        if not blocking:
            status = "waited-and-cleared" if waited_runs else "clear"
            break

        for r in blocking:
            rid = str(r.get("id", ""))
            if rid and rid not in waited_runs:
                waited_runs.append(rid)

        remaining = deadline - time.monotonic()
        if remaining <= 0:
            print(f"warning: timed out waiting for {args.workflow} ({waited_runs}); continuing", file=sys.stderr)
            status = "timeout-fail-open"
            break

        sleep_for = min(max(1, args.interval), remaining)
        print(f"waiting {sleep_for:.0f}s for active {args.workflow} run(s): {', '.join(waited_runs)}", flush=True)
        time.sleep(sleep_for)

    elapsed = int(round(time.monotonic() - started))
    append_output(
        env.get("GITHUB_OUTPUT"),
        {"wait_status": status, "wait_seconds": str(elapsed)},
    )
    print(json.dumps({"wait_status": status, "wait_seconds": elapsed, "waited_runs": waited_runs}))
    append_summary(
        env.get("GITHUB_STEP_SUMMARY"),
        f"### Wait for warm cache\n\n- **status:** `{status}`\n- **wait_seconds:** `{elapsed}`\n"
        + (f"- **runs observed:** `{', '.join(waited_runs)}`\n" if waited_runs else ""),
    )
    return 0


def classify_cache_state(
    cache_hit: str,
    target_dir: Path,
    profile: str,
    cargo_home: Path | None,
    target: str | None = None,
) -> tuple[str, dict]:
    deps_dir = (target_dir / target / profile / "deps") if target else (target_dir / profile / "deps")
    rustc_info = target_dir / ".rustc_info.json"
    registry_cache = (cargo_home / "registry" / "cache") if cargo_home else None
    deps_present = deps_dir.is_dir() and any(deps_dir.iterdir())
    rustc_info_present = rustc_info.is_file()
    registry_present = bool(registry_cache and registry_cache.is_dir() and any(registry_cache.iterdir()))

    normalized_hit = cache_hit.strip().lower()
    if normalized_hit == "true":
        state = "exact"
    elif deps_present or rustc_info_present or registry_present:
        state = "partial"
    else:
        state = "absent"

    details = {
        "cache_hit_output": normalized_hit or "empty",
        "cache_state": state,
        "deps_present": deps_present,
        "rustc_info_present": rustc_info_present,
        "registry_present": registry_present,
    }
    return state, details


def cmd_classify_cache(args: argparse.Namespace) -> int:
    env = os.environ
    cargo_home_raw = env.get("CARGO_HOME") or str(Path.home() / ".cargo")
    target = (args.target or "").strip() or None
    state, details = classify_cache_state(
        args.cache_hit or "",
        Path(args.target_dir),
        args.profile,
        Path(cargo_home_raw),
        target=target,
    )
    append_output(env.get("GITHUB_OUTPUT"), {"cache_state": state})
    print(json.dumps(details))
    deps_label = f"target/{target}/{args.profile}/deps" if target else f"target/{args.profile}/deps"
    append_summary(
        env.get("GITHUB_STEP_SUMMARY"),
        "### Cache restoration\n\n"
        f"- **state:** `{state}`\n"
        f"- **rust-cache `cache-hit`:** `{details['cache_hit_output']}`\n"
        f"- **`{deps_label}` present:** `{details['deps_present']}`\n"
        f"- **registry cache present:** `{details['registry_present']}`\n",
    )
    return 0


def timer_path(phase: str) -> Path:
    base = Path(os.environ.get("RUNNER_TEMP", ".")) / "release-timers"
    base.mkdir(parents=True, exist_ok=True)
    return base / f"{phase}.json"


def cmd_mark(args: argparse.Namespace) -> int:
    path = timer_path(args.phase)
    now = time.time()
    if args.action == "start":
        path.write_text(json.dumps({"start": now}), encoding="utf-8")
    else:
        data = json.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}
        start = float(data.get("start", now))
        data["end"] = now
        data["seconds"] = round(max(0.0, now - start), 2)
        path.write_text(json.dumps(data), encoding="utf-8")
        print(f"phase {args.phase}: {data['seconds']:.2f}s")
    return 0


def cmd_record_metrics(args: argparse.Namespace) -> int:
    env = os.environ
    base = Path(env.get("RUNNER_TEMP", ".")) / "release-timers"
    phases: dict[str, float] = {}
    if base.is_dir():
        for item in sorted(base.glob("*.json")):
            try:
                data = json.loads(item.read_text(encoding="utf-8"))
                if "seconds" in data:
                    phases[item.stem] = float(data["seconds"])
            except (OSError, json.JSONDecodeError, ValueError):
                continue

    dist_hashes: dict[str, str] = {}
    dist_path = Path(args.dist_dir) if args.dist_dir else None
    if dist_path and dist_path.is_dir():
        for f in sorted(dist_path.iterdir()):
            if f.is_file():
                with f.open("rb") as handle:
                    digest = hashlib.sha256()
                    for chunk in iter(lambda: handle.read(1024 * 1024), b""):
                        digest.update(chunk)
                    dist_hashes[f.name] = digest.hexdigest()

    payload = {
        "job": args.job,
        "sha": env.get("GITHUB_SHA", ""),
        "os": args.os or env.get("RUNNER_OS", ""),
        "profile": args.profile,
        "shared_key": args.shared_key,
        "cache_state": args.cache_state or "unknown",
        "rustflags": env.get("RUSTFLAGS", ""),
        "sccache": "enabled" if env.get("RUSTC_WRAPPER") == "sccache" else "disabled",
        "phases_seconds": phases,
        "total_measured_seconds": round(sum(phases.values()), 2),
        "dist_sha256": dist_hashes,
    }
    print(json.dumps(payload))

    lines = [
        f"### Metrics ({args.job})",
        "",
        "| Field | Value |",
        "|---|---|",
        f"| SHA | `{payload['sha']}` |",
        f"| OS | `{payload['os']}` |",
        f"| Profile | `{payload['profile']}` |",
        f"| Shared key | `{payload['shared_key']}` |",
        f"| Cache state | `{payload['cache_state']}` |",
        f"| sccache | `{payload['sccache']}` |",
        f"| Total measured | `{payload['total_measured_seconds']:.2f}s` |",
    ]
    if phases:
        lines.extend(["", "| Phase | Seconds |", "|---|---|"])
        for k, v in phases.items():
            lines.append(f"| `{k}` | `{v:.2f}s` |")
    if dist_hashes:
        lines.extend(["", "| Artifact | SHA-256 |", "|---|---|"])
        for name, digest in dist_hashes.items():
            lines.append(f"| `{name}` | `{digest}` |")
    append_summary(env.get("GITHUB_STEP_SUMMARY"), "\n".join(lines))
    return 0


def candidate_ticket(run_id: str, suffix: str, result: dict) -> str:
    # Same canonical inventory as candidate.py. The publisher independently
    # verifies the completed run and the downloaded ZIPs before signing.
    platforms = ("linux", "windows", "macos-arm64", "macos-x86_64")
    expected = sorted(f"release-{platform}{suffix}" for platform in platforms)
    files = sorted(result["artifacts"], key=lambda a: a["name"])
    if result["total_count"] != len(files) or [a["name"] for a in files] != expected:
        raise ValueError("Incomplete or unexpected candidate inventory")
    for item in files:
        if item["expired"] or not re.fullmatch(r"sha256:[a-f0-9]{64}", item["digest"] or ""):
            raise ValueError("Expired candidate or missing artifact digest")
    rows = [[a["id"], a["name"], a["digest"]] for a in files]
    return f"candidate:{run_id}:{hashlib.sha256(json.dumps(rows).encode()).hexdigest()}"


def cmd_candidate_summary(args: argparse.Namespace) -> int:
    env = os.environ
    repo, run_id = env["GITHUB_REPOSITORY"], env["GITHUB_RUN_ID"]
    result = gh_api(f"repos/{repo}/actions/runs/{run_id}/artifacts")
    ticket = candidate_ticket(run_id, env["SUFFIX"], result)
    version = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?", version):
        raise ValueError("Invalid version")
    append_summary(
        env["GITHUB_STEP_SUMMARY"],
        "### Release candidate\n\n"
        "After the run succeeds, review and test all four artifacts. "
        "To publish the reviewed commit within three days, use this annotated tag.\n\n"
        f"```bash\ngit tag -a v{version} {env['GITHUB_SHA']} -m '{ticket}'\n"
        f"git push origin refs/tags/v{version}\n```\n",
    )
    return 0


def verify_candidate_evidence(
    repo: str,
    run_id: str,
    sha: str,
    app: str,
    expected_os: list[str],
    dist_dir: Path,
    api_fn=gh_api,
    release_branch: str | None = None,
) -> dict:
    run = api_fn(f"repos/{repo}/actions/runs/{run_id}")
    checks = {
        "event": run.get("event") == ("push" if release_branch else "workflow_dispatch"),
        "branch": run.get("head_branch") == (release_branch or "main"),
        "sha": run.get("head_sha") == sha,
        "conclusion": run.get("conclusion") == "success",
        "status": run.get("status") == "completed",
        "attempt": run.get("run_attempt") == 1,
        "path": run.get("path") == ".github/workflows/release.yml",
        "repo": (run.get("head_repository") or {}).get("full_name") == repo,
    }
    failed = [k for k, ok in checks.items() if not ok]
    if failed:
        raise ValueError(f"Candidate run failed trust checks: {', '.join(failed)}")

    jobs = api_fn(f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100").get("jobs", [])
    matched_os: dict[str, str | list[str]] = {}
    for os_label, expected_count in Counter(expected_os).items():
        successful = [
            j for j in jobs
            if j.get("status") == "completed"
            and j.get("conclusion") == "success"
            and j.get("run_attempt") == 1
            and os_label in [str(l) for l in j.get("labels", [])]
        ]
        if os_label.startswith("macos-"):
            if not any(j.get("name") == "macos / test (macos-x86_64)" for j in successful):
                raise ValueError("Missing successful macOS release tests")
        else:
            if not any(j.get("name") == f"test ({os_label})" for j in successful):
                raise ValueError(f"Missing successful release tests for {os_label}")
        matches = [j for j in successful if "build" in str(j.get("name", "")).lower()]
        if len(matches) != expected_count:
            raise ValueError(
                f"Expected {expected_count} successful build job(s) for {os_label}, found {len(matches)}"
            )
        names = sorted(str(m.get("name", "")) for m in matches)
        if os_label.startswith("macos-") and expected_count == 2:
            if names != ["macos / build (macos-arm64)", "macos / build (macos-x86_64)"]:
                raise ValueError("Expected distinct macOS arm64 and x86_64 builds")
        matched_os[os_label] = names[0] if expected_count == 1 else names

    if not dist_dir.is_dir():
        raise ValueError("Missing dist directory after restore")
    files = sorted(f.name for f in dist_dir.iterdir() if f.is_file())
    if not files:
        raise ValueError("Empty dist directory after restore")
    for name in files:
        if name == "SHA256SUMS" or name.endswith(".update"):
            raise ValueError(f"Unexpected pre-signed file in dist: {name}")
    for platform in ("linux", "windows"):
        bin_path = dist_dir / f"{app}-{platform}-x86_64.bin"
        if not bin_path.is_file() or bin_path.stat().st_size == 0:
            raise ValueError(f"Missing or empty restored binary: {bin_path.name}")

    return {"run_id": run_id, "sha": sha, "matched_os": matched_os, "files": files}


def cmd_verify_candidate_jobs(args: argparse.Namespace) -> int:
    env = os.environ
    ticket = args.ticket or env.get("TICKET", "")
    if not re.fullmatch(r"candidate:[1-9]\d*:[a-f0-9]{64}", ticket):
        raise ValueError("Invalid candidate ticket format")
    run_id = ticket.split(":")[1]
    repo = args.repo or env["GITHUB_REPOSITORY"]
    sha = args.sha or git_output(["rev-parse", "HEAD"]).strip()
    result = verify_candidate_evidence(
        repo=repo,
        run_id=run_id,
        sha=sha,
        app=args.app,
        expected_os=args.expected_os,
        dist_dir=Path(args.dist_dir),
    )
    print(json.dumps(result))
    append_summary(
        env.get("GITHUB_STEP_SUMMARY"),
        "### Candidate provenance verified\n\n"
        f"- **run_id:** `{result['run_id']}`\n"
        f"- **sha:** `{result['sha']}`\n"
        f"- **matched build jobs:** `{json.dumps(result['matched_os'])}`\n",
    )
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Release pipeline helpers")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_key = sub.add_parser("profile-key")
    p_key.add_argument("--manifest", default="Cargo.toml")

    p_det = sub.add_parser("detect-warm")
    p_det.add_argument("--event", default=None)
    p_det.add_argument("--before", default=None)
    p_det.add_argument("--after", default=None)

    p_guard = sub.add_parser("guard-warm")
    p_guard.add_argument("--repo", default=None)
    p_guard.add_argument("--workflow", default="release.yml")

    p_wait = sub.add_parser("wait-for-warm")
    p_wait.add_argument("--repo", default=None)
    p_wait.add_argument("--workflow", default="release-cache.yml")
    p_wait.add_argument("--os", default=None)
    p_wait.add_argument("--interval", type=int, default=10)
    p_wait.add_argument("--max-wait", type=int, default=30)

    p_cache = sub.add_parser("classify-cache")
    p_cache.add_argument("--cache-hit", default="")
    p_cache.add_argument("--target-dir", default="target")
    p_cache.add_argument("--profile", default="release")
    p_cache.add_argument("--target", default="")

    p_mark = sub.add_parser("mark")
    p_mark.add_argument("phase")
    p_mark.add_argument("action", choices=["start", "end"])

    p_rec = sub.add_parser("record-metrics")
    p_rec.add_argument("--job", required=True)
    p_rec.add_argument("--os", default=None)
    p_rec.add_argument("--profile", default="release")
    p_rec.add_argument("--shared-key", default="release-v2")
    p_rec.add_argument("--cache-state", default="unknown")
    p_rec.add_argument("--dist-dir", default=None)

    sub.add_parser("candidate-summary")

    p_ver = sub.add_parser("verify-candidate-jobs")
    p_ver.add_argument("--repo", default=None)
    p_ver.add_argument("--sha", default=None)
    p_ver.add_argument("--ticket", default=None)
    p_ver.add_argument("--app", required=True)
    p_ver.add_argument("--expected-os", action="append", required=True)
    p_ver.add_argument("--dist-dir", default="dist")

    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    handlers = {
        "profile-key": cmd_profile_key,
        "detect-warm": cmd_detect_warm,
        "guard-warm": cmd_guard_warm,
        "wait-for-warm": cmd_wait_for_warm,
        "classify-cache": cmd_classify_cache,
        "mark": cmd_mark,
        "record-metrics": cmd_record_metrics,
        "candidate-summary": cmd_candidate_summary,
        "verify-candidate-jobs": cmd_verify_candidate_jobs,
    }
    return handlers[args.cmd](args)


if __name__ == "__main__":
    sys.exit(main())
