# Release builds

Push the version commit to a branch such as `build/release-0.10.1` and open
the release PR against `main`. The first push starts unsigned packages.
The workflow also recognizes `chore/release-*` and `release/**`. A later
push replaces the previous build of that branch. Keep the branch current
with main before merging so the two Git trees match.

After merging, push the usual annotated version tag on the merge commit.
Only a tag can publish. If the branch build is still running, the tag waits
for it. A failed build stops publication. Inspect the failure before retrying.
A fresh tag run can build from source if there is no eligible first attempt,
the files expired after three days, the merge changed the tree, or the update
key or repository visibility changed. A manual candidate ticket takes
precedence and remains bound to its exact main commit.

Automatic reuse requires a merged PR from this repository, matching Git
trees, the release workflow on the PR head, successful jobs for all platforms,
and four artifacts with verified digests. The publisher checks the inventory
again before signing. Branch builds have read permissions and do not enter
the release environment.

The three test jobs run alongside four package builds. Tests use the release
profile with optimization level 1 and LTO disabled. On Intel macOS, the
test job compiles non-workspace dependencies at level 0 to reduce cold
compilation time. Distributed binaries use
the unmodified release profile. Main warms separate caches for each target
and operation. A temporary empty binary lets Cargo build dependencies without
linking the application in the cache workflow. Only the package jobs produce
distributable files.

The target is 20 minutes from PR creation through GitHub publication.
The publish job uses the PR creation, merge and release publication timestamps
to include queueing, review and tag delays. Its summary reports both the total
and the time after merge. A warning flags an overrun without interrupting
publication. Tags without an associated merged main PR have no PR duration.

When investigating a slow run, compare the longest job with the elapsed time
before merge. Check the cache and phase summaries for that job. Each warm job
has a separate concurrency group and skips compilation on an exact cache hit.
Automatic promotion downloads all four archives concurrently and checks
their individual digests and file names before signing.

## Merge coordination

The additional main ruleset requires the `release/merge-window` commit
status. The oldest ready release PR from a local release branch takes
priority. Other PRs can run CI but must wait to merge. Closing, merging or
returning that PR to draft releases the reservation. A stale release branch
must be rebased on main. Each change of head starts a fresh package build.
A draft, a fork or a PR targeting another base cannot reserve main.

The coordinator runs trusted main code with permission to post commit
statuses. It refreshes all open main PRs after relevant PR events and main
pushes. If a GitHub event is missed, run **Coordinate releases** on main.
The release workflow still verifies exact trees and package provenance.
A tag without a matching build retains the full build fallback.

## macOS cache

The warm and package workflows share a per-target dependency key. It includes
the compiler, SDK, flags, Cargo configuration, dependency graph, profiles
and manifest build settings. Local versions and descriptive package metadata
do not cause a miss. Cargo still builds and tests the actual checkout.
A member manifest or Cargo configuration change triggers a cache check.
Monday and Thursday maintenance restores active entries and rebuilds missing
ones. GitHub may evict caches under storage pressure.
