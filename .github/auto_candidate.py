"""Promote unsigned release branch packages only after an exact merge to main."""
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

import candidate
from scripts import release_pipeline as pipeline


def merged_source(repo, sha):
    for pr in candidate.api(repo, f"commits/{sha}/pulls"):
        head = pr["head"]
        if not (pr["merged_at"] and pr["merge_commit_sha"] == sha
                and pr["base"]["ref"] == "main" and pr["base"]["repo"]["full_name"] == repo
                and (head["repo"] or {}).get("full_name") == repo
                and re.fullmatch(r"(?:(?:build|chore)/release-|release/).+", head["ref"])):
            continue
        tree = candidate.api(repo, "git/commits/" + head["sha"])["tree"]["sha"]
        if tree == pipeline.git_output(["rev-parse", "HEAD^{tree}"]).strip():
            return head["ref"], head["sha"]
    return None


def matches(run, repo, source):
    branch, commit = source
    return (run["event"] == "push" and run["head_branch"] == branch
            and run["head_sha"] == commit and run["run_attempt"] == 1
            and run["path"] == ".github/workflows/release.yml"
            and run["display_title"] == "Release branch packages"
            and (run["head_repository"] or {}).get("full_name") == repo)


def inventory(repo, run_id, suffix):
    result = candidate.api(repo, f"actions/runs/{run_id}/artifacts")
    return result["artifacts"], pipeline.candidate_ticket(run_id, suffix, result)


def find(repo, source, suffix):
    if not source:
        return ""
    endpoint = f"actions/workflows/release.yml/runs?event=push&head_sha={source[1]}"
    runs = candidate.api(repo, endpoint)["workflow_runs"]
    run = next((r for r in runs if matches(r, repo, source)), None)
    if not run:
        return ""
    run_id = str(run["id"])
    print(f"Following release branch run {run_id}", flush=True)
    deadline = time.monotonic() + 100 * 60
    failures = 0
    while run["status"] in pipeline.ACTIVE_STATUSES:
        candidate.require(time.monotonic() < deadline, "Candidate still running; retry tag job")
        time.sleep(8)
        try:
            run = candidate.api(repo, "actions/runs/" + run_id)
        except subprocess.CalledProcessError:
            failures += 1
            if failures >= 3:
                raise
            continue
        failures = 0
        candidate.require(matches(run, repo, source), "Candidate changed while waiting")
    candidate.require(run["status"] == "completed" and run["conclusion"] == "success",
                      f"Release branch run {run_id} did not succeed. Inspect it before retrying.")
    try:
        return inventory(repo, run_id, suffix)[1]
    except ValueError as exc:
        print(f"Cannot reuse packages: {exc}")
        return ""


def download_packages(repo, files, dest):
    # Verify each ZIP in isolation before assembling the signing directory.
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        folders = [Path(tmp) / str(i) for i in range(len(files))]
        with ThreadPoolExecutor(max_workers=4) as pool:
            jobs = [pool.submit(candidate.download, repo, [item], folder)
                    for item, folder in zip(files, folders)]
            for job in jobs:
                job.result()
        paths = [path for folder in folders for path in folder.iterdir()]
        candidate.require(len({path.name for path in paths}) == len(paths), "Duplicate release file")
        dest.mkdir()
        for path in paths:
            path.rename(dest / path.name)


def report_timing(repo, sha, tag, summary):
    pulls = candidate.api(repo, f"commits/{sha}/pulls")
    pr = next((p for p in pulls if p["merged_at"] and p["merge_commit_sha"] == sha
               and p["base"]["ref"] == "main" and p["base"]["repo"]["full_name"] == repo), None)
    if not pr:
        print("::notice::No merged main PR for this tag. PR-to-publication time unavailable.")
        return
    release = candidate.api(repo, "releases/tags/" + tag)
    opened, merged, published = (datetime.fromisoformat(t) for t in
                                 (pr["created_at"], pr["merged_at"], release["published_at"]))
    total = int((published - opened).total_seconds())
    after = int((published - merged).total_seconds())
    message = (f"PR #{pr['number']} to publication: {total // 60}m {total % 60:02d}s "
               f"(target 20m). Merge to publication: {after // 60}m {after % 60:02d}s.")
    pipeline.append_summary(summary, "### Release timing\n\n" + message)
    print(("::warning::" if total > 1200 else "::notice::") + message)


def restore(repo, sha, suffix, ticket):
    candidate.require(not candidate.marker(repo, os.environ["GITHUB_REF_NAME"], sha), "Tag changed")
    source = merged_source(repo, sha)
    candidate.require(source and re.fullmatch(r"candidate:[1-9]\d*:[a-f0-9]{64}", ticket),
                      "Missing merged release branch or invalid ticket")
    run_id = ticket.split(":")[1]
    run = candidate.api(repo, "actions/runs/" + run_id)
    candidate.require(matches(run, repo, source) and run["status"] == "completed"
                      and run["conclusion"] == "success", "Untrusted branch run")
    files, expected = inventory(repo, run_id, suffix)
    candidate.require(ticket == expected, "Candidate inventory changed")
    download_packages(repo, files, Path("dist"))
    pipeline.verify_candidate_evidence(
        repo, run_id, source[1], "cajonera",
        ["ubuntu-22.04", "windows-latest", "macos-15-intel", "macos-15-intel"],
        Path("dist"), release_branch=source[0])


def main(command):
    env = os.environ
    repo = env["GITHUB_REPOSITORY"]
    sha = pipeline.git_output(["rev-parse", "HEAD"]).strip()
    if command == "timing":
        try:
            report_timing(repo, sha, env["GITHUB_REF_NAME"], env["GITHUB_STEP_SUMMARY"])
        except (OSError, KeyError, TypeError, ValueError, subprocess.CalledProcessError) as exc:
            print(f"::warning::Published successfully but timing was unavailable: {exc}")
        return
    suffix = candidate.context(env["PRIVATE_REPO"], env["RUNE_UPDATE_KEY"])
    if command == "prepare":
        pipeline.append_output(env["GITHUB_OUTPUT"], {"mode": "build", "suffix": suffix})
    elif command == "find":
        ticket = find(repo, merged_source(repo, sha), suffix)
        if ticket:
            pipeline.append_output(env["GITHUB_OUTPUT"], {"mode": "restore", "ticket": ticket})
        else:
            print("No matching release branch packages. Building from the tag.")
    elif command == "restore":
        restore(repo, sha, suffix, env["TICKET"])
    else:
        raise ValueError("Unknown command")


if __name__ == "__main__":
    main(sys.argv[1])
