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
profile with optimization level 1 and LTO disabled. Distributed binaries use
the unmodified release profile. Main warms separate caches for each target
and operation. A temporary empty binary lets Cargo build dependencies without
linking the application in the cache workflow. Only the package jobs produce
distributable files.

Measure elapsed time from the first release branch push through publication.
Check the job summaries for cache hits, test and build durations. The tag
duration alone excludes work that already finished during review.
