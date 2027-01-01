#!/usr/bin/env python3
"""Count which crates recent Laravel Rust commits changed.

  history.py CHECKOUT [--commits 500] [--revision REV]

CHECKOUT needs the history of REV. A commit counts for a crate when it changed
a file the crate is built from: its manifest, its build script or its `src`.
The root manifest and lockfile count as `workspace`, since they can affect all.
This shows how often an edit looks like the benchmark's, and measures no build.
"""
import argparse, collections, json, re, subprocess
from pathlib import Path

ap = argparse.ArgumentParser()
ap.add_argument('checkout', type=Path)
ap.add_argument('--commits', type=int, default=500)
ap.add_argument('--revision', default='ae98a69b4e90fe634950b6e7e59cb7366fa7c67a')
args = ap.parse_args()
log = subprocess.run(['git', '-C', str(args.checkout), 'log', '--first-parent', '-m', '--name-only', f'-{args.commits}',
                      '--format=%x00%H %cs', args.revision], check=True, capture_output=True, text=True).stdout
commits = []
for entry in log.split('\0')[1:]:
    head, *files = [line for line in entry.splitlines() if line]
    crates = set()
    for file in files:
        match = re.match(r'(?:((?:crates|macros)/[^/]+)/)?(?:src/.*|build\.rs|Cargo\.toml)$', file)
        if file in ('Cargo.toml', 'Cargo.lock'):
            crates.add('workspace')
        elif match:
            crates.add(match[1] or 'root')
    commits.append((*head.split(), crates))
built = [c for c in commits if c[2]]
count = collections.Counter(crate for c in built for crate in c[2])
alone = collections.Counter(next(iter(c[2])) for c in built if len(c[2]) == 1)
ranked = lambda counter: dict(sorted(counter.items(), key=lambda item: (-item[1], item[0])))
print(json.dumps({
    'revision': args.revision, 'commits': len(commits), 'newest': commits[0][:2], 'oldest': commits[-1][:2],
    'changed_a_crate': len(built), 'changed_only_the_root_crate': sum(c[2] == {'root'} for c in built),
    'commits_per_crate': ranked(count), 'commits_changing_only_this_crate': ranked(alone),
}, indent=1))
