#!/usr/bin/env bash
# Runs the jobs named in KEEP from one of Struo's workflows, with their text
# unchanged, at the commit the earlier runs used.
set -euo pipefail
# The job starts in the runner's home directory, which this user cannot read.
cd ~
commit=${COMMIT:-fa4947bd}
checkout=~/pipelines/checkouts/tuist__struo
mkdir -p "${checkout%/*}"
git clone -q --filter=blob:none --no-checkout https://github.com/tuist/struo "$checkout"
git -C "$checkout" sparse-checkout set --no-cone /.github/ action.yml action.yaml
git -C "$checkout" checkout -q -B main "$commit"
git -C "$checkout" log -1 --oneline

STRUO=$(find ~/struo -name struo -type f -perm -u+x | head -1)
export STRUO MACHINES="tuist-linux tuist-linux-large" PIPELINES_PATH="$HOME/pipelines/node/bin:/usr/local/bin:/usr/bin:/bin"
"$STRUO" --version
exec bash ~/prototype/run.sh tuist/struo run vcs.ref_changed "$WORKFLOW"
