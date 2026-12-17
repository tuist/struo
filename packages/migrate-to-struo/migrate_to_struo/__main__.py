"""Migrate to Struo: converts a Bazel workspace into `struo.star` packages.

    python3 -m migrate_to_struo WORKSPACE              # preview, writes nothing
    python3 -m migrate_to_struo WORKSPACE --out DIR    # migrated copy in DIR
    python3 -m migrate_to_struo WORKSPACE --in-place   # add struo.star files

Bazel files are never modified or removed. The exit status is 2 when any
behavior could not be migrated, so scripts notice partial migrations.
"""

import argparse
import shutil
import sys
from pathlib import Path

from .report import render_report
from .workspace import migrate

STRUO_FILES = ("struo.star", "struo.toml")


def main(argv=None):
    parser = argparse.ArgumentParser(prog="migrate-to-struo", description=__doc__.splitlines()[0])
    parser.add_argument("workspace", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--out", type=Path, help="copy the workspace here and write the migration into the copy")
    mode.add_argument("--in-place", action="store_true", help="write struo.star files next to the Bazel files")
    args = parser.parse_args(argv)

    if not (args.workspace / "MODULE.bazel").exists() and not (args.workspace / "WORKSPACE").exists():
        parser.error(f"{args.workspace} has no MODULE.bazel or WORKSPACE; pass the Bazel workspace root")
    migration = migrate(args.workspace)
    report = render_report(migration)

    if not args.out and not args.in_place:
        for package in migration.packages:
            print(f"==> {package.path or '.'}/struo.star")
            print(migration.render(package))
        print(report)
        print("Preview only. Re-run with --out DIR or --in-place to write these files.")
        return _status(migration)

    destination = args.out or args.workspace
    if args.out:
        if args.out.exists():
            parser.error(f"{args.out} already exists; choose a new directory")
        shutil.copytree(args.workspace, args.out, symlinks=True, ignore=shutil.ignore_patterns("bazel-*", ".git"))
    for package in migration.packages:
        directory = destination / package.path
        existing = [name for name in STRUO_FILES if (directory / name).exists()]
        if existing:
            parser.error(f"{directory / existing[0]} already exists; migrate-to-struo does not overwrite Struo files")
    if (destination / "MIGRATION.md").exists():
        parser.error(f"{destination / 'MIGRATION.md'} already exists; move it aside and run again")
    for package in migration.packages:
        (destination / package.path / "struo.star").write_text(migration.render(package))
    (destination / "MIGRATION.md").write_text(report)
    counts = _counts(migration)
    print(f"Wrote {len(migration.packages)} struo.star files and MIGRATION.md to {destination}.")
    print(f"{counts['targets']} targets migrated; {counts['unsupported']} unsupported, {counts['changed']} changed, {counts['dropped']} dropped. See MIGRATION.md.")
    return _status(migration)


def _counts(migration):
    counts = {"unsupported": 0, "changed": 0, "dropped": 0}
    for finding in migration.findings:
        counts[finding.severity] += 1
    counts["targets"] = sum(len(p.targets) for p in migration.packages)
    return counts


def _status(migration):
    return 2 if any(f.severity == "unsupported" for f in migration.findings) else 0


if __name__ == "__main__":
    sys.exit(main())
