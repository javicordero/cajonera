"""Serialize merges during a release PR without stopping parallel CI."""
import json
import os
import re
import subprocess

CONTEXT = "release/merge-window"


def is_release(pr, repo):
    head = pr["head"]
    return (not pr["draft"] and (head["repo"] or {}).get("full_name") == repo
            and re.fullmatch(r"(?:(?:build|chore)/release-[^/]+|release/.+)", head["ref"]))


def decisions(pulls, repo, current):
    releases = [p for p in pulls if is_release(p, repo)]
    owner = min(releases, key=lambda p: p["number"], default=None)
    # Statuses apply to commits, so publish only one decision per SHA.
    heads = {p["head"]["sha"] for p in pulls}
    if owner:
        release_sha = owner["head"]["sha"]
        for sha in sorted(heads - {release_sha}):
            yield sha, "pending", f"Waiting for release PR #{owner['number']} to merge, close or return to draft"
        if not current(release_sha):
            yield release_sha, "failure", "Update the release branch from main before merging"
        elif sum(p["head"]["sha"] == release_sha for p in pulls) > 1:
            yield release_sha, "failure", "Close the duplicate PR sharing this release commit"
        else:
            yield release_sha, "success", f"Release PR #{owner['number']} has priority"
    else:
        for sha in sorted(heads):
            yield sha, "success", "No release PR is waiting"


def main():
    repo = os.environ["GITHUB_REPOSITORY"]

    def api(path, *args):
        return json.loads(subprocess.check_output(
            ["gh", "api", f"repos/{repo}/{path}", *args]))

    pages = api("pulls?state=open&base=main&per_page=100", "--paginate", "--slurp")
    pulls = [p for page in pages for p in page]
    if not pulls:
        return
    base = api("git/ref/heads/main")["object"]["sha"]

    def current(sha):
        return api(f"compare/{base}...{sha}?per_page=1")["behind_by"] == 0

    for sha, state, description in decisions(pulls, repo, current):
        previous = api(f"commits/{sha}/status?per_page=100")["statuses"]
        if any(s["context"] == CONTEXT and s["state"] == state
               and s["description"] == description for s in previous):
            continue
        print(sha, state, description)
        api(f"statuses/{sha}", "-f", f"context={CONTEXT}", "-f", f"state={state}",
            "-f", f"description={description}")


if __name__ == "__main__":
    main()
