"""Sort the changed files by the CI jobs they can affect.

Writes the files that need the Rust jobs to one list, and those of them that a
test target in struo.star can read to another, for `struo test --changed-path`.
"""

import argparse
from pathlib import Path
import subprocess
import sys

# Everything outside these directories needs the Rust jobs, so a new top-level
# directory is checked until someone decides otherwise.
UNRELATED = (
    ".agents/",
    ".blick/",
    "assets/",
    "benchmarks/",
    "prototypes/",
    "rfcs/",
    "socials/",
    "web/",
)
# These directories hold everything the Rust jobs run, and some of it reads a
# file from a directory above.
READERS = ("crates", "mise/tasks", "packages", "spec")


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


def is_named(path, readers):
    """Whether a tracked file below `readers` names `path`."""
    # Many fixtures have a `README.md`, so a file at the root counts only when
    # something names it from the root.
    name = path if "/" in path else f"REPO_ROOT/{path}"
    found = subprocess.run(
        ["git", "grep", "--quiet", "--fixed-strings", "-e", name, "--", *readers]
    )
    if found.returncode not in (0, 1):
        raise RuntimeError(f"git grep failed for {path}")
    return found.returncode == 0


def needs_rust_jobs(path, is_named=is_named):
    unrelated = path.startswith(UNRELATED) or ("/" not in path and path.endswith(".md"))
    return not unrelated or is_named(path, READERS)


def needs_graph_tests(path, is_named=is_named):
    """Only ShellSpec reads the specs, and the documents that only specs name."""
    if not needs_rust_jobs(path, is_named):
        return False
    return not path.startswith((*UNRELATED, "spec/")) or is_named(path, ("crates",))


def last_checked(candidates, head):
    """The newest commit that passed and that `head` contains."""
    for commit in candidates:
        found = subprocess.run(
            ["git", "merge-base", "--is-ancestor", commit, head], capture_output=True
        )
        if found.returncode == 0:
            return commit
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--head", required=True)
    parser.add_argument(
        "--base",
        action="append",
        default=[],
        help="Commit to compare with. When repeated, the first one that head contains.",
    )
    parser.add_argument("--rust-jobs", required=True, type=Path)
    parser.add_argument("--graph-tests", required=True, type=Path)
    args = parser.parse_args()
    base = last_checked(args.base, args.head)
    if base is None:
        print("No checked commit to compare with")
        return 2
    print(f"Comparing {args.head} with {base}")
    # Without rename detection, a moved file reports its old path as well.
    changed = git("diff", "-z", "--name-only", "--no-renames", base, args.head)
    changed = [path for path in changed.split("\0") if path]
    rust_jobs = [path for path in changed if needs_rust_jobs(path)]
    graph_tests = [path for path in rust_jobs if needs_graph_tests(path)]
    args.rust_jobs.write_text("".join(f"{path}\n" for path in rust_jobs))
    args.graph_tests.write_text("".join(f"{path}\n" for path in graph_tests))
    for path in changed:
        jobs = "graph tests" if path in graph_tests else "Rust jobs" if path in rust_jobs else "none"
        print(f"- {path}: {jobs}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
