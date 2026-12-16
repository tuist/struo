#!/usr/bin/env bash
set -euo pipefail
backup="$PWD/.amp/in/orb-backup"
test ! -e "$backup/prior-scratch.tar.gz"
find .amp/in/orb-backup -mindepth 1 -maxdepth 1 -type d ! -name 'codex-final-*' -print0 > "$backup/prior-scratch-directories.list0"
tar -czf "$backup/prior-scratch.tar.gz" --null -T "$backup/prior-scratch-directories.list0"
tar -dzf "$backup/prior-scratch.tar.gz"
sha256sum "$backup/prior-scratch.tar.gz" > "$backup/prior-scratch.sha256"
while IFS= read -r -d '' directory; do
  rm -rf -- "$directory"
done < "$backup/prior-scratch-directories.list0"
test ! -e "$backup/prior-engine-binaries.tar.gz"
tar -czf "$backup/prior-engine-binaries.tar.gz" .struo/benchmarks/bin
tar -dzf "$backup/prior-engine-binaries.tar.gz"
sha256sum "$backup/prior-engine-binaries.tar.gz" > "$backup/prior-engine-binaries.sha256"
rm -rf -- .struo/benchmarks/bin
df -B1 -T .
