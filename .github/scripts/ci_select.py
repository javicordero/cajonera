"""Selective CI planner, fast architecture/packaging guard, targeted runner, and pre-push gate.

Autonomous single-file script (Python 3.10+ stdlib only) designed to live at
`tools/ci_select.py` and be copied verbatim to `.github/scripts/ci_select.py`.

Commands (run from the consumer repository root):
  plan --base SHA --head SHA   Classify changes and write mode/packages to GITHUB_OUTPUT.
  guard                        Fast pre-build checks: metadata, cycles/layers, Inno/packaging.
  test --base SHA --head SHA   Run targeted cargo test using full cargo metadata graph.
  pre-push                     Validate git pre-push stdin refs, tree, guard, fmt, tests.
"""
from __future__ import annotations

import argparse
from collections import deque
from dataclasses import dataclass
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
from typing import Iterable, Sequence

# --- Constants ---

HEX_SHA_RE = re.compile(r"^[0-9a-fA-F]{40}(?:[0-9a-fA-F]{24})?$")
ROOT_DOC_RE = re.compile(r"^(?:README(?:\.[A-Za-z0-9_-]+)?\.md|AGENTS\.md|CHANGELOG\.md|CONTRIBUTING\.md|SECURITY\.md|LICENSE(?:[.-][A-Za-z0-9._-]+)?|NOTICE)$")
ISS_APP_VERSION_RE = re.compile(r'^\s*#define\s+AppVersion\s+"([^"]+)"\s*$')
ISS_APP_VERSION_NUM_RE = re.compile(r'^\s*#define\s+AppVersionNumeric\s+"([^"]+)"\s*$')
NSI_VERSION_RE = re.compile(r'^\s*!define\s+VERSION\s+"([^"]+)"\s*$')
PKGBUILD_VER_RE = re.compile(r'^\s*pkgver=([^\s#]+)\s*$')
EMBED_MACRO_RE = re.compile(r'include_(?:str|bytes)!\s*\(\s*"([^"]+)"')
RERUN_IF_CHANGED_RE = re.compile(r'cargo:rerun-if-changed=([^\s")]+)')

SHARED_OR_CI_FILES = frozenset({
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain",
    "rust-toolchain.toml",
    "rustfmt.toml",
    ".rustfmt.toml",
    "clippy.toml",
    ".clippy.toml",
    "deny.toml",
})

# Verified repository layering rules, keyed dynamically by package name.
# Each entry maps (package_name, forbidden_direct_or_transitive_dep_names, allow_transitive).
# External UI/platform crate names are matched directly by dependency name (normal/build).
LAYER_RULES: tuple[tuple[str, frozenset[str], bool, str], ...] = (
    (
        "cacharrito-core",
        frozenset({"rune", "winit", "wgpu", "wayland-client", "wayland-sys"}),
        False,
        "cacharrito-core must not depend on UI or Wayland crates",
    ),
    (
        "cacharrito-config",
        frozenset({"rune", "winit", "wgpu", "wayland-client", "wayland-sys"}),
        False,
        "cacharrito-config must not depend on UI or Wayland crates",
    ),
    (
        "cajonera-core",
        frozenset({"rune", "winit", "wgpu"}),
        False,
        "cajonera-core must not depend on UI crates",
    ),
    (
        "cajonera-winshare",
        frozenset({"rune", "winit", "wgpu"}),
        False,
        "cajonera-winshare must not depend on UI crates",
    ),
)

VALID_MODES = ("docs", "packaging", "selected", "full")
MODE_RANK = {mode: idx for idx, mode in enumerate(VALID_MODES)}


# --- Data types ---


@dataclass(frozen=True)
class Plan:
    mode: str
    packages: tuple[str, ...]
    reason: str
    changed_files: tuple[str, ...] = ()

    def packages_str(self) -> str:
        return " ".join(self.packages)


@dataclass(frozen=True)
class PackageInfo:
    pkg_id: str
    name: str
    version: str
    manifest_dir: str  # POSIX path relative to workspace_root; "" for root package.
    is_workspace_member: bool


@dataclass(frozen=True)
class WorkspaceGraph:
    root: Path
    members: dict[str, PackageInfo]  # keyed by package name
    by_id: dict[str, PackageInfo]    # keyed by package id
    # Forward edges among workspace members: pkg -> set of dep pkg names
    normal_deps: dict[str, set[str]]
    all_deps: dict[str, set[str]]
    # External / raw declared dependency names per member (normal/build/dev)
    declared_deps: dict[str, set[str]]
    # Normal+build raw declared dependency names per member
    runtime_dep_names: dict[str, set[str]]


# --- Helpers ---


def normalize_posix(path: str) -> str:
    value = path.replace("\\", "/").strip()
    while value.startswith("./"):
        value = value[2:]
    return value.rstrip("/")


def is_zero_sha(sha: str) -> bool:
    return bool(HEX_SHA_RE.fullmatch(sha)) and all(ch == "0" for ch in sha)


def is_safe_git_ref(value: str) -> bool:
    return bool(value) and not value.startswith("-") and "\x00" not in value


def run_cmd(
    args: Sequence[str],
    cwd: Path,
    *,
    capture: bool = True,
    check: bool = False,
) -> subprocess.CompletedProcess[str]:
    """Run a command strictly as an argv list (never shell=True)."""
    return subprocess.run(
        list(args),
        cwd=str(cwd),
        shell=False,
        text=True,
        encoding="utf-8",
        errors="replace",
        stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.PIPE if capture else None,
        check=check,
    )


def resolve_cargo_cmd(repo: Path) -> list[str]:
    """Return ['cargo'] or ['cargo', '+stable'] when rustup has no active toolchain."""
    cargo = ["cargo"]
    if (
        shutil.which("rustup")
        and not any(repo.glob("rust-toolchain*"))
        and run_cmd(["rustup", "show", "active-toolchain"], repo).returncode != 0
    ):
        cargo.append("+stable")
    return cargo


def load_cargo_metadata(repo: Path, *, no_deps: bool) -> dict:
    if not (repo / "Cargo.lock").is_file():
        raise ValueError("Missing Cargo.lock")
    cmd = [*resolve_cargo_cmd(repo), "metadata", "--locked", "--format-version", "1"]
    if no_deps:
        cmd.append("--no-deps")
    proc = run_cmd(cmd, repo, capture=True)
    if proc.returncode != 0:
        detail = (proc.stderr or proc.stdout or "").strip()
        raise ValueError(f"cargo metadata failed: {detail}")
    try:
        data = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        raise ValueError(f"Invalid cargo metadata JSON: {exc}") from exc
    if not isinstance(data, dict) or "packages" not in data or "workspace_members" not in data:
        raise ValueError("Unexpected cargo metadata structure")
    return data


def _rel_dir_posix(manifest_path: str, workspace_root: Path) -> str:
    manifest_dir = Path(manifest_path).resolve().parent
    root_resolved = workspace_root.resolve()
    try:
        rel = manifest_dir.relative_to(root_resolved)
    except ValueError:
        return ""
    text = rel.as_posix()
    return "" if text == "." else text


def build_workspace_graph(meta: dict, repo: Path) -> WorkspaceGraph:
    ws_root = Path(meta.get("workspace_root") or repo).resolve()
    member_ids = set(meta.get("workspace_members", []))
    members: dict[str, PackageInfo] = {}
    by_id: dict[str, PackageInfo] = {}
    declared_deps: dict[str, set[str]] = {}
    runtime_dep_names: dict[str, set[str]] = {}

    for pkg in meta.get("packages", []):
        pkg_id = str(pkg["id"])
        name = str(pkg["name"])
        is_member = pkg_id in member_ids
        info = PackageInfo(
            pkg_id=pkg_id,
            name=name,
            version=str(pkg["version"]),
            manifest_dir=_rel_dir_posix(str(pkg["manifest_path"]), ws_root),
            is_workspace_member=is_member,
        )
        by_id[pkg_id] = info
        if is_member:
            members[name] = info
            all_raw: set[str] = set()
            rt_raw: set[str] = set()
            for dep in pkg.get("dependencies", []):
                dep_name = str(dep.get("name", ""))
                kind = dep.get("kind")  # None (normal), "dev", "build"
                if dep_name:
                    all_raw.add(dep_name)
                    if kind != "dev":
                        rt_raw.add(dep_name)
            declared_deps[name] = all_raw
            runtime_dep_names[name] = rt_raw

    normal_deps: dict[str, set[str]] = {name: set() for name in members}
    all_deps: dict[str, set[str]] = {name: set() for name in members}

    resolve = meta.get("resolve")
    if isinstance(resolve, dict) and isinstance(resolve.get("nodes"), list):
        # Full cargo metadata graph: use exact resolved edges (handles renames/targets/features).
        for node in resolve["nodes"]:
            src_info = by_id.get(str(node.get("id", "")))
            if src_info is None or not src_info.is_workspace_member:
                continue
            src = src_info.name
            deps_entries = node.get("deps")
            if isinstance(deps_entries, list):
                for entry in deps_entries:
                    dst_info = by_id.get(str(entry.get("pkg", "")))
                    if dst_info is None or not dst_info.is_workspace_member:
                        continue
                    dst = dst_info.name
                    all_deps[src].add(dst)
                    dep_kinds = entry.get("dep_kinds") or []
                    if not dep_kinds or any(k.get("kind") != "dev" for k in dep_kinds):
                        normal_deps[src].add(dst)
            else:
                for dep_id in node.get("dependencies", []):
                    dst_info = by_id.get(str(dep_id))
                    if dst_info is None or not dst_info.is_workspace_member:
                        continue
                    all_deps[src].add(dst_info.name)
                    normal_deps[src].add(dst_info.name)
    else:
        # --no-deps path (used by plan and guard): derive member edges from manifest dependencies.
        for pkg in meta.get("packages", []):
            src_info = by_id.get(str(pkg["id"]))
            if src_info is None or not src_info.is_workspace_member:
                continue
            src = src_info.name
            for dep in pkg.get("dependencies", []):
                dep_name = str(dep.get("package") or dep.get("name") or "")
                if dep_name in members:
                    all_deps[src].add(dep_name)
                    if dep.get("kind") != "dev":
                        normal_deps[src].add(dep_name)

    return WorkspaceGraph(
        root=ws_root,
        members=members,
        by_id=by_id,
        normal_deps=normal_deps,
        all_deps=all_deps,
        declared_deps=declared_deps,
        runtime_dep_names=runtime_dep_names,
    )


def transitive_consumers(graph: WorkspaceGraph, changed: Iterable[str]) -> list[str]:
    """Return sorted workspace members affected by `changed`, including transitive consumers."""
    reverse: dict[str, set[str]] = {name: set() for name in graph.members}
    for src, deps in graph.all_deps.items():
        for dst in deps:
            if dst != src and dst in reverse:
                reverse[dst].add(src)

    visited: set[str] = set()
    queue: deque[str] = deque()
    for pkg in changed:
        if pkg in graph.members and pkg not in visited:
            visited.add(pkg)
            queue.append(pkg)

    while queue:
        current = queue.popleft()
        for consumer in sorted(reverse.get(current, ())):
            if consumer not in visited:
                visited.add(consumer)
                queue.append(consumer)

    return sorted(visited)


def find_cycles(edges: dict[str, set[str]]) -> list[list[str]]:
    """Find directed cycles among distinct nodes (self-edges ignored)."""
    cycles: list[list[str]] = []
    state: dict[str, int] = {}  # 0/absent=unvisited, 1=visiting, 2=done
    stack: list[str] = []

    def dfs(node: str) -> None:
        state[node] = 1
        stack.append(node)
        for nxt in sorted(edges.get(node, ())):
            if nxt == node or nxt not in edges:
                continue
            nxt_state = state.get(nxt, 0)
            if nxt_state == 0:
                dfs(nxt)
            elif nxt_state == 1:
                idx = stack.index(nxt)
                cycles.append(stack[idx:] + [nxt])
        stack.pop()
        state[node] = 2

    for node in sorted(edges):
        if state.get(node, 0) == 0:
            dfs(node)
    return cycles


def canonical_repo_version(graph: WorkspaceGraph, repo: Path) -> str:
    """Resolve the canonical app/workspace version without false positives."""
    # 1. Root package manifest (<root>/Cargo.toml) if it is a workspace member.
    for info in graph.members.values():
        if info.manifest_dir == "":
            return info.version
    # 2. Member matching directory name or ending with "-app".
    repo_name = repo.resolve().name.lower()
    for name in sorted(graph.members):
        if name.lower() == repo_name:
            return graph.members[name].version
    app_members = sorted(name for name in graph.members if name.endswith("-app"))
    if len(app_members) == 1:
        return graph.members[app_members[0]].version
    # 3. Single distinct version across non-vendor members.
    versions = sorted({
        info.version
        for info in graph.members.values()
        if not info.manifest_dir.startswith("vendor/")
    })
    if len(versions) == 1:
        return versions[0]
    raise ValueError(f"Could not determine unambiguous repo version from members: {versions}")


def _real_posix_bash() -> str | None:
    """Locate a usable POSIX bash, skipping Windows WSL System32\\bash.exe stub."""
    candidates = []
    found = shutil.which("bash")
    if found:
        candidates.append(found)
    if os.name == "nt":
        for extra in (
            r"C:\Program Files\Git\bin\bash.exe",
            r"C:\Program Files (x86)\Git\bin\bash.exe",
        ):
            if Path(extra).is_file():
                candidates.append(extra)
    for cand in candidates:
        norm = cand.replace("/", "\\").lower()
        if os.name == "nt" and norm.endswith(r"\windows\system32\bash.exe"):
            continue
        return cand
    return None


# --- Git diff & classification ---


def parse_diff_name_status_z(output: str) -> tuple[list[str], str | None]:
    """Parse `git diff --name-status -z -M` output.

    Returns (paths, ambiguous_reason). Any rename/copy/typechange/unmerged/unknown
    status yields an ambiguous_reason so the planner falls back to `full`.
    """
    if not output:
        return [], "empty diff"
    tokens = output.split("\0")
    if tokens and tokens[-1] == "":
        tokens.pop()
    if not tokens:
        return [], "empty diff"

    paths: list[str] = []
    idx = 0
    while idx < len(tokens):
        status = tokens[idx]
        idx += 1
        if not status:
            return [], "malformed empty status in git diff"
        code = status[0]
        if code in ("R", "C"):
            return [], f"rename or copy detected ({status})"
        if code not in ("A", "M", "D"):
            return [], f"ambiguous git status ({status})"
        if idx >= len(tokens):
            return [], "truncated git diff output"
        path = normalize_posix(tokens[idx])
        idx += 1
        if not path:
            return [], "empty path in git diff output"
        paths.append(path)
    return paths, None


def get_changed_files(repo: Path, base: str, head: str) -> tuple[list[str], str | None]:
    if not is_safe_git_ref(base) or not is_safe_git_ref(head):
        return [], "invalid git ref"
    if is_zero_sha(base) or is_zero_sha(head):
        return [], "zero SHA in diff range"
    for ref in (base, head):
        check = run_cmd(["git", "cat-file", "-e", f"{ref}^{{commit}}"], repo, capture=True)
        if check.returncode != 0:
            return [], f"unresolvable commit {ref}"
    proc = run_cmd(
        ["git", "diff", "--name-status", "-z", "-M", base, head],
        repo,
        capture=True,
    )
    if proc.returncode != 0:
        return [], f"git diff failed: {(proc.stderr or '').strip()}"
    return parse_diff_name_status_z(proc.stdout)


def _scan_embedded_doc_refs(repo: Path) -> set[str]:
    """Return normalized filenames/paths referenced in include_str!/include_bytes! macros."""
    refs: set[str] = set()
    for folder, dirs, files in os.walk(repo):
        dirs[:] = [d for d in dirs if d not in ("target", ".git")]
        for filename in files:
            if not filename.endswith(".rs"):
                continue
            path = Path(folder) / filename
            try:
                text = path.read_text(encoding="utf-8", errors="ignore")
            except OSError:
                continue
            for match in EMBED_MACRO_RE.finditer(text):
                raw = normalize_posix(match.group(1))
                if raw:
                    refs.add(raw)
                    refs.add(PurePosixPath(raw).name)
    return refs


def _scan_build_rs_refs(repo: Path, graph: WorkspaceGraph) -> dict[str, set[str]]:
    """Map normalized repo-relative paths (files or directories) referenced by build.rs to package names."""
    mapping: dict[str, set[str]] = {}
    for info in graph.members.values():
        member_dir = repo / info.manifest_dir if info.manifest_dir else repo
        build_rs = member_dir / "build.rs"
        if not build_rs.is_file():
            continue
        try:
            text = build_rs.read_text(encoding="utf-8", errors="ignore")
        except OSError:
            continue
        for match in RERUN_IF_CHANGED_RE.finditer(text):
            raw = normalize_posix(match.group(1))
            if not raw:
                continue
            resolved = normalize_posix(os.path.normpath(os.path.join(info.manifest_dir, raw)))
            if not resolved or resolved == "." or resolved.startswith("../"):
                continue
            mapping.setdefault(resolved, set()).add(info.name)
    return mapping


def _match_build_rs_owners(path: str, build_rs_refs: dict[str, set[str]]) -> set[str]:
    """Return all workspace member names whose build.rs watches `path` (exact file or parent dir)."""
    owners: set[str] = set()
    for ref, pkgs in build_rs_refs.items():
        if path == ref or path.startswith(ref + "/"):
            owners.update(pkgs)
    return owners


def _is_pure_doc(path: str, embedded_refs: set[str]) -> bool:
    name = PurePosixPath(path).name
    if name in embedded_refs or path in embedded_refs:
        return False
    if "/" not in path and ROOT_DOC_RE.fullmatch(path):
        return True
    if path.startswith("docs/") and path.lower().endswith(".md"):
        return True
    return False


def _is_unambiguous_packaging(path: str) -> bool:
    if path in ("flake.nix", "flake.lock") or path.startswith("nix/"):
        return True
    if not path.startswith("packaging/"):
        return False
    if path.startswith("packaging/windows/"):
        return False
    if path.startswith("packaging/out/"):
        return False
    # Only skip compilation when the guard actually parses this format.
    return path.endswith(".sh") or PurePosixPath(path).name == "PKGBUILD"


def _owner_member(path: str, graph: WorkspaceGraph) -> PackageInfo | None:
    """Find the workspace member whose manifest_dir is the longest prefix of `path`."""
    best: PackageInfo | None = None
    for info in graph.members.values():
        if not info.manifest_dir:
            continue
        prefix = info.manifest_dir + "/"
        if path.startswith(prefix):
            if best is None or len(info.manifest_dir) > len(best.manifest_dir):
                best = info
    if best is not None:
        return best
    # Root package owns only standard Rust source/test/bench/example/build.rs paths.
    for info in graph.members.values():
        if info.manifest_dir == "":
            if path == "build.rs" or path.startswith(("src/", "tests/", "benches/", "examples/")):
                return info
    return None


def classify_changes(
    repo: Path,
    graph: WorkspaceGraph,
    changed_files: Sequence[str],
) -> Plan:
    if not changed_files:
        return Plan(mode="full", packages=(), reason="empty diff")

    has_doc = False
    has_packaging = False
    touched_packages: set[str] = set()
    embedded_refs: set[str] | None = None
    build_rs_refs: dict[str, set[str]] | None = None

    for path in changed_files:
        # 1. CI workflows/scripts and root shared manifests/configs always trigger full.
        if path.startswith(".github/") or path.startswith(".cargo/") or path in SHARED_OR_CI_FILES:
            return Plan(
                mode="full",
                packages=(),
                reason=f"shared/CI/dependency change: {path}",
                changed_files=tuple(changed_files),
            )

        # 2. Pure docs (skip if embedded via include_str!/include_bytes!).
        if ("/" not in path and ROOT_DOC_RE.fullmatch(path)) or (
            path.startswith("docs/") and path.lower().endswith(".md")
        ):
            if embedded_refs is None:
                embedded_refs = _scan_embedded_doc_refs(repo)
            if _is_pure_doc(path, embedded_refs):
                has_doc = True
                continue
            return Plan(
                mode="full",
                packages=(),
                reason=f"doc file may be embedded: {path}",
                changed_files=tuple(changed_files),
            )

        # 3. Packaging & Nix files (check build.rs references first!).
        if path.startswith("packaging/") or path in ("flake.nix", "flake.lock") or path.startswith("nix/"):
            if build_rs_refs is None:
                build_rs_refs = _scan_build_rs_refs(repo, graph)
            ref_owners = _match_build_rs_owners(path, build_rs_refs)
            if ref_owners:
                touched_packages.update(ref_owners)
                continue
            if _is_unambiguous_packaging(path):
                has_packaging = True
                continue
            return Plan(
                mode="full",
                packages=(),
                reason=f"ambiguous or build-linked packaging change: {path}",
                changed_files=tuple(changed_files),
            )

        # 4. Vendored crates are treated as shared -> full.
        if path.startswith("vendor/") or path.startswith("third_party/"):
            return Plan(
                mode="full",
                packages=(),
                reason=f"vendored dependency change: {path}",
                changed_files=tuple(changed_files),
            )

        # 5. Map to owning workspace member (or build.rs-watched root resource such as locales/).
        owner = _owner_member(path, graph)
        if owner is None:
            if build_rs_refs is None:
                build_rs_refs = _scan_build_rs_refs(repo, graph)
            ref_owners = _match_build_rs_owners(path, build_rs_refs)
            if ref_owners:
                touched_packages.update(ref_owners)
                continue
            if path.startswith("assets/") and "cajonera" in graph.members:
                touched_packages.add("cajonera")
                continue
            return Plan(
                mode="full",
                packages=(),
                reason=f"unmapped or shared file: {path}",
                changed_files=tuple(changed_files),
            )

        # Any member Cargo.toml change can alter deps/features/lints -> full.
        if PurePosixPath(path).name == "Cargo.toml":
            return Plan(
                mode="full",
                packages=(),
                reason=f"manifest change: {path}",
                changed_files=tuple(changed_files),
            )

        touched_packages.add(owner.name)

    if touched_packages:
        selected = transitive_consumers(graph, touched_packages)
        if not selected:
            return Plan(
                mode="full",
                packages=(),
                reason="unable to resolve selected workspace members",
                changed_files=tuple(changed_files),
            )
        all_members = sorted(graph.members)
        if selected == all_members:
            return Plan(
                mode="full",
                packages=(),
                reason="all workspace members affected",
                changed_files=tuple(changed_files),
            )
        return Plan(
            mode="selected",
            packages=tuple(selected),
            reason=f"affected crates (with transitive consumers): {', '.join(selected)}",
            changed_files=tuple(changed_files),
        )

    if has_packaging:
        return Plan(
            mode="packaging",
            packages=(),
            reason="packaging-only changes",
            changed_files=tuple(changed_files),
        )

    if has_doc:
        return Plan(
            mode="docs",
            packages=(),
            reason="docs-only changes",
            changed_files=tuple(changed_files),
        )

    return Plan(
        mode="full",
        packages=(),
        reason="ambiguous classification",
        changed_files=tuple(changed_files),
    )


def compute_plan(repo: Path, base: str, head: str) -> Plan:
    changed, ambiguous = get_changed_files(repo, base, head)
    if ambiguous is not None:
        return Plan(mode="full", packages=(), reason=ambiguous)
    # Avoid downloading the dependency graph for CI, shared manifests or documentation.
    if any(path.startswith((".github/", ".cargo/", "vendor/", "third_party/"))
           or path in SHARED_OR_CI_FILES or PurePosixPath(path).name == "Cargo.toml"
           for path in changed):
        return Plan(mode="full", packages=(), reason="shared inputs changed", changed_files=tuple(changed))
    # Workspace member edges are present in --no-deps metadata, avoiding network
    # index downloads and git dependency clones (e.g. Rune) during CI planning.
    try:
        meta = load_cargo_metadata(repo, no_deps=True)
        graph = build_workspace_graph(meta, repo)
    except ValueError as exc:
        return Plan(
            mode="full",
            packages=(),
            reason=f"metadata fallback: {exc}",
            changed_files=tuple(changed),
        )
    return classify_changes(repo, graph, changed)


def merge_plans(plans: Sequence[Plan]) -> Plan:
    """Merge multiple ref plans conservatively."""
    if not plans:
        return Plan(mode="docs", packages=(), reason="no branch refs to validate")
    if any(p.mode == "full" for p in plans):
        reasons = [p.reason for p in plans if p.mode == "full"]
        return Plan(mode="full", packages=(), reason="; ".join(reasons))
    selected_pkgs: set[str] = set()
    for p in plans:
        if p.mode == "selected":
            selected_pkgs.update(p.packages)
    if selected_pkgs:
        ordered = tuple(sorted(selected_pkgs))
        return Plan(
            mode="selected",
            packages=ordered,
            reason=f"merged selected crates: {', '.join(ordered)}",
        )
    best = max(plans, key=lambda p: MODE_RANK[p.mode])
    return best


def write_github_output(plan: Plan) -> None:
    out_path = os.environ.get("GITHUB_OUTPUT")
    if not out_path:
        return
    with open(out_path, "a", encoding="utf-8") as fh:
        fh.write(f"mode={plan.mode}\n")
        fh.write(f"packages={plan.packages_str()}\n")


def print_plan_summary(plan: Plan) -> None:
    print(f"mode={plan.mode}")
    print(f"packages={plan.packages_str()}")
    print(f"reason={plan.reason}")


# --- Guard checks ---


def check_architecture(graph: WorkspaceGraph) -> list[str]:
    """Verify no inter-crate cycles and no violated layering rules."""
    errors: list[str] = []

    # Cycles on normal+build edges between distinct workspace members (self-dev-deps ignored).
    cycles = find_cycles(graph.normal_deps)
    for cycle in cycles:
        errors.append(f"dependency cycle: {' -> '.join(cycle)}")

    # Verified repository-specific layering rules.
    for pkg_name, forbidden, check_transitive, desc in LAYER_RULES:
        if pkg_name not in graph.members:
            continue
        direct_rt = graph.runtime_dep_names.get(pkg_name, set())
        direct_all = graph.declared_deps.get(pkg_name, set())
        check_set = direct_all if check_transitive else direct_rt
        hits = sorted(check_set & forbidden)
        if hits:
            errors.append(f"layer violation ({pkg_name}): {', '.join(hits)} ({desc})")
        if check_transitive:
            # Traverse internal normal+all edges to check transitive forbidden internal crates.
            seen: set[str] = set()
            stack = list(graph.all_deps.get(pkg_name, ()))
            while stack:
                cur = stack.pop()
                if cur == pkg_name or cur in seen:
                    continue
                seen.add(cur)
                if cur in forbidden:
                    errors.append(
                        f"transitive layer violation ({pkg_name} -> {cur}): {desc}"
                    )
                stack.extend(graph.all_deps.get(cur, ()))
    return errors


def check_packaging(repo: Path, version: str) -> tuple[list[str], list[str]]:
    """Verify Inno Setup / NSIS versions and Linux shell syntax.

    Returns (errors, warnings). Stale PKGBUILDs emit warnings instead of false positives.
    """
    errors: list[str] = []
    warnings: list[str] = []
    packaging = repo / "packaging"
    if not packaging.is_dir():
        return errors, warnings

    for iss_path in sorted(packaging.glob("*.iss")):
        text = iss_path.read_text(encoding="utf-8-sig", errors="replace")
        found_app_ver = None
        found_num_ver = None
        for line in text.splitlines():
            m = ISS_APP_VERSION_RE.match(line)
            if m:
                found_app_ver = m.group(1)
            mn = ISS_APP_VERSION_NUM_RE.match(line)
            if mn:
                found_num_ver = mn.group(1)
        rel = iss_path.relative_to(repo).as_posix()
        if found_app_ver is not None and found_app_ver != version:
            errors.append(f"{rel}: AppVersion={found_app_ver} != Cargo version {version}")
        if found_num_ver is not None and not (
            found_num_ver == f"{version}.0" or found_num_ver.startswith(f"{version}.")
        ):
            errors.append(
                f"{rel}: AppVersionNumeric={found_num_ver} != Cargo version {version}.0"
            )

    for nsi_path in sorted(packaging.glob("*.nsi")):
        text = nsi_path.read_text(encoding="utf-8-sig", errors="replace")
        rel = nsi_path.relative_to(repo).as_posix()
        for line in text.splitlines():
            m = NSI_VERSION_RE.match(line)
            if m and m.group(1) != version:
                errors.append(f"{rel}: VERSION={m.group(1)} != Cargo version {version}")

    for pkgbuild in sorted(packaging.rglob("PKGBUILD")):
        text = pkgbuild.read_text(encoding="utf-8", errors="replace")
        rel = pkgbuild.relative_to(repo).as_posix()
        for line in text.splitlines():
            m = PKGBUILD_VER_RE.match(line)
            if m and m.group(1) != version:
                warnings.append(
                    f"{rel}: pkgver={m.group(1)} != Cargo version {version} (non-fatal)"
                )

    linux_scripts = sorted([*packaging.rglob("*.sh"), *packaging.rglob("PKGBUILD")])
    if linux_scripts:
        bash = _real_posix_bash()
        if bash is None:
            errors.append("Bash is required for packaging syntax checks")
        else:
            for script in linux_scripts:
                rel = script.relative_to(repo).as_posix()
                if os.name == "nt":
                    # Avoid false positives from Windows core.autocrlf=true checkouts.
                    raw = script.read_bytes()
                    if b"\r\n" in raw:
                        lf_bytes = raw.replace(b"\r\n", b"\n")
                        proc = subprocess.run(
                            [bash, "-n"],
                            cwd=str(repo),
                            shell=False,
                            input=lf_bytes,
                            stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE,
                            check=False,
                        )
                        if proc.returncode == 0:
                            warnings.append(f"{rel}: CRLF in working tree (checked as LF)")
                            continue
                proc = run_cmd([bash, "-n", rel], repo, capture=True)
                if proc.returncode != 0:
                    detail = (proc.stderr or proc.stdout or "").strip()
                    errors.append(f"{rel}: bash -n failed: {detail}")

    return errors, warnings


def run_guard(repo: Path) -> int:
    try:
        meta = load_cargo_metadata(repo, no_deps=True)
        graph = build_workspace_graph(meta, repo)
    except ValueError as exc:
        print(f"guard FAILED: {exc}", file=sys.stderr)
        return 1

    errors: list[str] = []
    warnings: list[str] = []

    errors.extend(check_architecture(graph))

    try:
        version = canonical_repo_version(graph, repo)
    except ValueError as exc:
        errors.append(str(exc))
    else:
        pkg_errors, pkg_warnings = check_packaging(repo, version)
        errors.extend(pkg_errors)
        warnings.extend(pkg_warnings)

    for warning in warnings:
        print(f"guard WARNING: {warning}")

    if errors:
        for err in errors:
            print(f"guard ERROR: {err}", file=sys.stderr)
        return 1

    print(
        f"guard OK: {len(graph.members)} workspace member(s), "
        f"version={version}, no cycles or layer/packaging violations"
    )
    return 0


# --- Test runner ---


def cargo_test_command(
    repo: Path,
    plan: Plan,
    *,
    runner: str = "cargo",
) -> list[str] | None:
    if plan.mode in ("docs", "packaging"):
        return None
    use_nextest = runner == "nextest" or (
        runner == "auto" and shutil.which("cargo-nextest") is not None
    )
    if use_nextest:
        cmd = [*resolve_cargo_cmd(repo), "nextest", "run", "--locked", "--no-fail-fast"]
    else:
        cmd = [*resolve_cargo_cmd(repo), "test", "--locked"]
    if plan.mode == "selected" and plan.packages:
        for pkg in plan.packages:
            cmd.extend(["-p", pkg])
    else:
        cmd.append("--workspace")
    return cmd


def run_test_for_plan(
    repo: Path,
    plan: Plan,
    *,
    dry_run: bool = False,
    runner: str = "cargo",
) -> int:
    print_plan_summary(plan)
    cmd = cargo_test_command(repo, plan, runner=runner)
    if cmd is None:
        print(f"Skipping cargo test (mode={plan.mode})")
        return 0
    print("+ " + " ".join(cmd), flush=True)
    if dry_run:
        return 0
    return run_cmd(cmd, repo, capture=False).returncode


# --- Pre-push protocol ---


@dataclass(frozen=True)
class PrePushRef:
    local_ref: str
    local_sha: str
    remote_ref: str
    remote_sha: str


def parse_pre_push_stdin(text: str) -> list[PrePushRef]:
    refs: list[PrePushRef] = []
    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        parts = line.split()
        if len(parts) != 4:
            raise ValueError(f"Malformed pre-push line (expected 4 fields): {line!r}")
        local_ref, local_sha, remote_ref, remote_sha = parts
        if not HEX_SHA_RE.fullmatch(local_sha) or not HEX_SHA_RE.fullmatch(remote_sha):
            raise ValueError(f"Invalid SHA in pre-push line: {line!r}")
        refs.append(PrePushRef(local_ref, local_sha, remote_ref, remote_sha))
    return refs


def _resolve_pre_push_base(repo: Path, ref: PrePushRef) -> str | None:
    """Find a safe base commit for a branch push, or None to trigger full."""
    if not is_zero_sha(ref.remote_sha):
        exists = run_cmd(
            ["git", "cat-file", "-e", f"{ref.remote_sha}^{{commit}}"],
            repo,
            capture=True,
        )
        if exists.returncode == 0:
            anc = run_cmd(
                ["git", "merge-base", "--is-ancestor", ref.remote_sha, ref.local_sha],
                repo,
                capture=True,
            )
            if anc.returncode == 0:
                return ref.remote_sha
        return None  # Rewritten history / force-push / missing remote object -> full.

    # New branch: compare against merge-base with origin/main, origin/master, main, or master.
    for candidate in ("origin/main", "origin/master", "main", "master"):
        mb = run_cmd(["git", "merge-base", ref.local_sha, candidate], repo, capture=True)
        if mb.returncode == 0 and mb.stdout.strip():
            base = mb.stdout.strip()
            if base != ref.local_sha:
                return base
    return None


def run_pre_push(repo: Path, stdin_text: str, *, dry_run: bool = False) -> int:
    try:
        refs = parse_pre_push_stdin(stdin_text)
    except ValueError as exc:
        print(f"pre-push ERROR: {exc}", file=sys.stderr)
        return 1

    if not refs:
        print("pre-push OK: no refs provided")
        return 0

    head_proc = run_cmd(["git", "rev-parse", "HEAD"], repo, capture=True)
    if head_proc.returncode != 0:
        print("pre-push ERROR: unable to resolve HEAD", file=sys.stderr)
        return 1
    head_sha = head_proc.stdout.strip()

    branch_refs: list[PrePushRef] = []
    for ref in refs:
        if is_zero_sha(ref.local_sha):
            print(f"pre-push skip delete: {ref.remote_ref}")
            continue
        if ref.remote_ref.startswith("refs/tags/") or ref.local_ref.startswith("refs/tags/"):
            obj_check = run_cmd(
                ["git", "cat-file", "-e", f"{ref.local_sha}^{{commit}}"],
                repo,
                capture=True,
            )
            if obj_check.returncode != 0:
                print(
                    f"pre-push ERROR: tag object {ref.local_ref} ({ref.local_sha}) does not peel to a commit",
                    file=sys.stderr,
                )
                return 1
            print(f"pre-push skip tag diff: {ref.remote_ref} -> {ref.local_sha[:12]}")
            continue
        commit_check = run_cmd(
            ["git", "cat-file", "-t", ref.local_sha],
            repo,
            capture=True,
        )
        if commit_check.returncode != 0 or commit_check.stdout.strip() != "commit":
            print(
                f"pre-push ERROR: local ref {ref.local_ref} ({ref.local_sha}) is not a commit",
                file=sys.stderr,
            )
            return 1
        if ref.local_sha != head_sha:
            print(
                f"pre-push ERROR: {ref.local_ref} ({ref.local_sha[:12]}) does not match HEAD ({head_sha[:12]}); "
                "check out the commit being pushed before validating.",
                file=sys.stderr,
            )
            return 1
        branch_refs.append(ref)

    if not branch_refs:
        print("pre-push OK: only deletes/tags")
        return 0

    status_proc = run_cmd(["git", "status", "--porcelain"], repo, capture=True)
    if status_proc.returncode != 0:
        print("pre-push ERROR: git status failed", file=sys.stderr)
        return 1
    if status_proc.stdout.strip():
        print(
            "pre-push ERROR: working tree is dirty; commit or stash changes so checks match the pushed SHA.",
            file=sys.stderr,
        )
        return 1

    plans: list[Plan] = []
    for ref in branch_refs:
        base = _resolve_pre_push_base(repo, ref)
        if base is None:
            plans.append(Plan(mode="full", packages=(), reason=f"no safe base for {ref.remote_ref}"))
        else:
            plans.append(compute_plan(repo, base, ref.local_sha))

    merged = merge_plans(plans)

    if not dry_run:
        guard_rc = run_guard(repo)
        if guard_rc != 0:
            return guard_rc
        fmt_cmd = [*resolve_cargo_cmd(repo), "fmt", "--all", "--check"]
        print("+ " + " ".join(fmt_cmd), flush=True)
        fmt_rc = run_cmd(fmt_cmd, repo, capture=False).returncode
        if fmt_rc != 0:
            return fmt_rc

    return run_test_for_plan(repo, merged, dry_run=dry_run)


# --- CLI ---


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Selective CI planner, fast guard, targeted test runner, and pre-push gate."
    )
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_plan = sub.add_parser("plan", help="Classify changes between --base and --head.")
    p_plan.add_argument("--base", required=True)
    p_plan.add_argument("--head", required=True)

    sub.add_parser("guard", help="Run fast pre-build metadata, architecture, and packaging checks.")

    p_test = sub.add_parser("test", help="Run targeted cargo test based on cargo metadata graph.")
    p_test.add_argument("--base", required=True)
    p_test.add_argument("--head", required=True)
    p_test.add_argument("--dry-run", action="store_true")
    p_test.add_argument(
        "--runner",
        choices=("cargo", "nextest", "auto"),
        default="cargo",
        help="Test runner to invoke (default: cargo).",
    )

    p_push = sub.add_parser("pre-push", help="Validate refs from git pre-push stdin.")
    p_push.add_argument("--dry-run", action="store_true")

    return parser


def main(argv: Sequence[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    repo = Path.cwd()

    if args.cmd == "plan":
        plan = compute_plan(repo, args.base, args.head)
        write_github_output(plan)
        print_plan_summary(plan)
        return 0
    if args.cmd == "guard":
        return run_guard(repo)
    if args.cmd == "test":
        plan = compute_plan(repo, args.base, args.head)
        return run_test_for_plan(repo, plan, dry_run=args.dry_run, runner=args.runner)
    if args.cmd == "pre-push":
        return run_pre_push(repo, sys.stdin.read(), dry_run=args.dry_run)

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
