#!/usr/bin/env python3
"""Compare two release builds of the search_latency example on the same filesystem."""
import argparse
import statistics
import subprocess
import tempfile
from pathlib import Path


def measure(binary, root, queries):
    output = subprocess.check_output([binary, root, *queries], text=True)
    for line in output.splitlines():
        query, first, total, count, digest, outcome = line.split(maxsplit=5)
        if not outcome.startswith("Completed"):
            raise RuntimeError(line)
        yield query, int(first), int(total), (count, digest, outcome)


def compare(binaries, root, queries, reps):
    print(root)
    samples = [{q: [] for q in queries} for _ in binaries]
    expected = {}
    for i in range(reps + 1):
        for j in (range(2) if i % 2 else (1, 0)):
            for q, first, total, result in measure(binaries[j], root, queries):
                if expected.setdefault(q, result) != result:
                    raise RuntimeError(f"{q}: {expected[q]} vs {result}")
                if i:
                    samples[j][q].append((first, total))
    for q in queries:
        times = []
        for sample in samples:
            if len(sample[q]) != reps:
                raise RuntimeError(f"Missing measurements for {q}")
            times.append(tuple(statistics.median(col) / 1000 for col in zip(*sample[q])))
        print(f"{q}: {expected[q][0]} hits; first/total ms: {times[0]} -> {times[1]}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--reps", default=21, type=int)
    parser.add_argument("--headers", type=Path, help="Optional second tree, e.g. /usr/include")
    args = parser.parse_args()
    binaries = (args.before.resolve(), args.after.resolve())
    # Keep both versions on the same directory tree, including iteration order.
    with tempfile.TemporaryDirectory(dir=".") as scratch:
        root = Path(scratch).resolve()
        for d in range(200):
            folder = root / f"folder-{d:03}"
            folder.mkdir()
            for i in range(250):
                prefix = "needle" if i == 0 else "report"
                (folder / f"{prefix}-{d:03}-{i:03}.txt").touch()
        compare(binaries, root, ["report", "needle", "zzzzz", "rpt"], args.reps)
    if args.headers:
        compare(binaries, args.headers.resolve(), ["string", "vector", "hpp"], args.reps)


if __name__ == "__main__":
    main()