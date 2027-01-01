#!/usr/bin/env bash
# Renders a social card at 2000x1124 (16:9).
#
#   socials/render.sh socials/release/2.17.2.json      -> socials/out/release-2.17.2.png
#   socials/render.sh socials/integration/vercel.json  -> socials/out/integration-vercel.png
#   socials/render.sh socials/head-start/helix.json    -> socials/out/head-start-helix.png and .mp4
#
# The template is the card.html next to the JSON file. Noora's tokens.css comes
# from the Hex package version pinned in web/mix.lock, and a provider logo URL
# (the `logo` field) is downloaded, both into socials/.cache/. A `results`
# field names a benchmark results directory whose JSON files are inlined as
# `data`. With a list of directories, files of the later ones are named
# `DIRECTORY/FILE`. A template that sets window.DURATION and window.frame(seconds) is also
# rendered as an MP4 at the JSON's `video.fps`. Needs curl, jq, tar,
# agent-browser (preinstalled in Amp orbs; `npm i -g agent-browser`) and, for
# videos, ffmpeg.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
data=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
template=$(dirname "$data")
name=$(basename "$template")-$(basename "$data" .json)
cache=$here/.cache
mkdir -p "$cache/logos" "$here/out"

noora=$(sed -n 's/.*"noora": {:hex, :noora, "\([^"]*\)".*/\1/p' "$here/../web/mix.lock")
if [[ ! -f $cache/noora-tokens.css || $(cat "$cache/noora-version" 2>/dev/null) != "$noora" ]]; then
  work=$(mktemp -d)
  curl -fsSL "https://repo.hex.pm/tarballs/noora-$noora.tar" | tar -x -C "$work"
  tar -xzf "$work/contents.tar.gz" -C "$work" priv/static/tokens.css
  mv "$work/priv/static/tokens.css" "$cache/noora-tokens.css"
  echo "$noora" > "$cache/noora-version"
  rm -rf "$work"
fi

card=$(jq -c . "$data")
logo=$(jq -r '.logo // empty' "$data")
if [[ $logo == http* ]]; then
  file=$(basename "$template")-$(basename "$data" .json).${logo##*.}
  [[ -f $cache/logos/$file ]] || curl -fsSL "$logo" -o "$cache/logos/$file"
  card=$(jq -c --arg logo "../.cache/logos/$file" '.logo = $logo' <<<"$card")
fi
# The page sits next to card.html so its relative paths resolve, with the data
# inlined so it renders from file:// without fetch().
page=$(mktemp --suffix=.html -p "$template")
frames=$(mktemp -d)
trap 'rm -rf "$page" "$frames"' EXIT
printf '%s' "$card" > "$frames/card.json"
mapfile -t results < <(jq -r '.results // empty | if type == "array" then .[] else . end' "$data")
if ((${#results[@]})); then
  (
    cd "$here/.."
    files=()
    for directory in "${results[@]}"; do files+=("$directory"/*.json); done
    jq -n --arg first "${results[0]}" 'reduce inputs as $f ({};
      (input_filename | split("/")) as $path
      | (if ($path[:-1] | join("/")) == $first then "" else $path[-2] + "/" end) as $directory
      | . + {($directory + ($path[-1] | rtrimstr(".json"))): $f})' "${files[@]}"
  ) >"$frames/data.json"
  jq -c --slurpfile data "$frames/data.json" '.data = $data[0]' "$frames/card.json" >"$frames/full.json"
  mv "$frames/full.json" "$frames/card.json"
fi
# A literal replacement: the data may contain characters sed treats specially.
CARD_FILE="$frames/card.json" perl -0pe 'BEGIN { local $/; open F, $ENV{CARD_FILE}; $c = <F> } s|<script>|<script>window.CARD = $c;|' "$template/card.html" > "$page"
agent-browser open "file://$page" >/dev/null
agent-browser set viewport 1000 562 2 >/dev/null
agent-browser wait 500 >/dev/null
agent-browser screenshot "$here/out/$name.png"

duration=$(agent-browser eval 'window.DURATION ?? 0' | tr -d '"')
if [[ $duration != 0 ]]; then
  fps=$(jq -r '.video.fps // 30' "$data")
  count=$(awk -v d="$duration" -v f="$fps" 'BEGIN { printf "%d", d * f }')
  for ((i = 0; i < count; i++)); do
    agent-browser eval "window.frame($i / $fps)" >/dev/null
    agent-browser screenshot "$frames/$(printf %05d "$i").png" >/dev/null
  done
  ffmpeg -loglevel error -y -framerate "$fps" -i "$frames/%05d.png" \
    -vf "scale=1920:1080:flags=lanczos,format=yuv420p" -c:v libx264 -preset slow -crf 18 -movflags +faststart \
    "$here/out/$name.mp4"
  echo "✓ Video saved to $here/out/$name.mp4 (${duration}s)"
fi
