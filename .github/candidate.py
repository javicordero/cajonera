"""Release candidates for GitHub Actions. Standalone; requires Python 3.11 and gh."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import zipfile


def require(condition, message):
    if not condition:
        raise ValueError(message)


def api(repo, path):
    return json.loads(subprocess.check_output(["gh", "api", f"repos/{repo}/{path}"]))


def validate_tag(tag, version, allow_suffix):
    require(re.fullmatch(r"v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?", tag), "Invalid tag")
    require(tag == "v" + version or (allow_suffix and tag.startswith("v" + version + "-")),
            "Tag does not match Cargo.toml")


def context(private, key):
    # A change in visibility can change the embedded update feed.
    return "-" + hashlib.sha256(f"{private}:{key}".encode()).hexdigest()[:20]


def marker(repo, tag, sha):
    obj = api(repo, "git/ref/tags/" + tag)["object"]
    message = ""
    if obj["type"] == "tag":
        annotated = api(repo, "git/tags/" + obj["sha"])
        message = annotated["message"].split("\n-----BEGIN ", 1)[0].strip()
        obj = annotated["object"]
    require(obj["type"] == "commit" and obj["sha"] == sha, "Tag moved")
    if not message.startswith("candidate:"):
        return ""
    require(re.fullmatch(r"candidate:[1-9]\d*:[a-f0-9]{64}", message), "Invalid candidate tag")
    return message


def inventory(repo, run_id, sha):
    require(re.fullmatch(r"[1-9]\d*", run_id), "Invalid run")
    base = f"actions/runs/{run_id}"
    run = api(repo, base)
    require(run["event"] == "workflow_dispatch" and run["head_branch"] == "main"
            and run["head_sha"] == sha and run["conclusion"] == "success"
            and run["status"] == "completed" and run["run_attempt"] == 1
            and run["path"] == ".github/workflows/release.yml"
            and run["head_repository"]["full_name"] == repo, "Untrusted or stale run")
    result = api(repo, base + "/artifacts")
    files = sorted(result["artifacts"], key=lambda a: a["name"])
    require(result["total_count"] == len(files) and files, "Missing artifacts")
    for item in files:
        require(not item["expired"] and re.fullmatch(r"sha256:[a-f0-9]{64}", item["digest"] or ""),
                "Expired artifact or missing digest")
    data = [[a["id"], a["name"], a["digest"]] for a in files]
    fingerprint = hashlib.sha256(json.dumps(data).encode()).hexdigest()
    return files, f"candidate:{run_id}:{fingerprint}"


def extract(archive, digest, dest):
    archive.seek(0)
    require("sha256:" + hashlib.file_digest(archive, "sha256").hexdigest() == digest, "Bad ZIP digest")
    with zipfile.ZipFile(archive) as z:
        require(z.infolist(), "Empty ZIP")
        for item in z.infolist():
            name = item.filename
            require(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_+.-]*", name)
                    and name != "SHA256SUMS" and not name.endswith(".update")
                    and item.file_size > 0, "Invalid release file")
            with z.open(item) as src, (dest / name).open("xb") as out:
                shutil.copyfileobj(src, out)


def download(repo, files, dest):
    dest.mkdir()
    for item in files:
        endpoint = f"repos/{repo}/actions/artifacts/{item['id']}/zip"
        with tempfile.TemporaryFile() as archive:
            subprocess.run(["gh", "api", endpoint], stdout=archive, check=True)
            extract(archive, item["digest"], dest)


def main():
    env = os.environ
    repo = env["GITHUB_REPOSITORY"]
    sha = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    key = env.get("RUNE_UPDATE_KEY", "")
    suffix = context(env["PRIVATE_REPO"], key)
    if sys.argv[1] == "plan":
        ticket = ""
        if env["GITHUB_EVENT_NAME"] == "push":
            tag = env["GITHUB_REF_NAME"]
            data = tomllib.loads(Path("Cargo.toml").read_text())
            version = data["package"]["version"] if "package" in data else data["workspace"]["package"]["version"]
            validate_tag(tag, version, env["ALLOW_SUFFIX"] == "true")
            ticket = marker(repo, tag, sha)
            suffix = ""
        with open(env["GITHUB_OUTPUT"], "a") as out:
            print("mode=" + ("restore" if ticket else "build"), file=out)
            print("ticket=" + ticket, "suffix=" + suffix, sep="\n", file=out)
    elif sys.argv[1] == "restore":
        ticket = env["TICKET"]
        require(marker(repo, env["GITHUB_REF_NAME"], sha) == ticket and ticket, "Tag changed")
        files, expected = inventory(repo, ticket.split(":")[1], sha)
        require(ticket == expected, "Artifacts changed since review")
        require(sorted(a["name"] for a in files) == sorted(n + suffix for n in sys.argv[2:]),
                "Unexpected platforms, key or visibility")
        download(repo, files, Path("dist"))
    else:
        raise ValueError("Unknown command")


if __name__ == "__main__":
    main()
