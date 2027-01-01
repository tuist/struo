# Struo Play

Add `experiments/<name>/public/index.html` here to publish at `play.struo.run/<name>`.
Use lowercase letters, digits and hyphens. Pages adds a trailing slash to directory URLs,
so use relative links for assets. The index picks up each folder automatically.
Optional `title.txt` and `description.txt` beside `public/` supply plain text for the
listing. Add `public/preview.png` for a thumbnail.

Play adds the site navigation, fonts and dark theme to standalone pages. Keep
the TV view free of site navigation. Scope custom standalone styles to
`body[data-playground="your-experiment-name"]` in `playground.css`. If you set
a content security policy, allow scripts, styles, fonts and images from `self`.

For a custom build, put `build.sh` beside `public/` instead of relying on the static
copy. Bash runs it with `-e` in the experiment directory on Ubuntu, with a 20-minute
timeout. Install any dependencies there and write only public files to the empty
absolute directory `$OUT_DIR`, including `index.html`. For example, a Go experiment
with a browser entry point can run:

```sh
GOOS=js GOARCH=wasm go build -o "$OUT_DIR/app.wasm" main.go
cp "$(go env GOROOT)/lib/wasm/wasm_exec.js" "$OUT_DIR/"
cp index.html "$OUT_DIR/"
```

Keep individual files at or below 25 MiB. Don't emit hidden files or symlinks.
Put response headers in `headers.json` next to `build.sh` or `public/`. For threaded
Wasm, these apply only to `/<name>` and `/<name>/*`:

```json
{
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Embedder-Policy": "require-corp"
}
```

All paths share browser storage. Keep Play anonymous: any experiment could read a
sign-in token another saved in local storage. For authenticated builds, keep the
anonymous demo at `/browser-build/` and link out with `rel="noopener"` to a separately
deployed app and gateway on a dedicated host. Use a host-only `__Host-` HttpOnly
session there, check the exact origin and protect against CSRF. Don't embed the
signed-in app. Builds share a runner but don't receive the Cloudflare token.

## Preview locally

From this directory with Python 3.11+ and Node 24:

```sh
python3 -m unittest discover
python3 build.py
npx --yes wrangler@4.177.0 pages dev dist --compatibility-date 2026-12-01
```

Rebuild after edits. The imported `remote-builds` HTML is the published output,
not the original template and source assets. It selects its layout by URL. Its
Open Graph URL still points at `/tv` and its social preview uses `/tv.png`.
The builder keeps `/remote-builds`, `/tv`, `/player`, both PNGs and the MP4 at their
original addresses. The index lists this experiment once. `tv`, `player`, `index`
and `404` are reserved.

## Deployment

Create the GitHub environment `play-production` first. Under deployment branches
and tags, allow only the branch `main` and no tags. Verify that restriction before
adding the environment variable `PLAY_CLOUDFLARE_ACCOUNT_ID` and environment secret
`PLAY_CLOUDFLARE_API_TOKEN`. Never set the token at repository or organization level.
[Cloudflare Pages Edit](https://developers.cloudflare.com/fundamentals/api/reference/permissions/#account-permissions)
can create, edit and delete Pages projects across the selected account. Scope it
to Tuist only. Review changes to workflows on `main` accordingly.

The `deploy play` workflow uploads to the existing `struo-play` project only on
`main`. There are no branch deployments. Start a new manual run on `main` to retry
or rebuild for dependencies changed outside Play. Reruns cannot publish old artifacts.
The first upload replaces the root redirect
with the index and publishes the first recovery manifest. All builds must succeed
for that upload because the hand-uploaded site has no manifest.

If a build fails, CI restores that experiment's files and headers from production
using the published `experiments.json` checksums. It omits failed new experiments,
publishes healthy updates and marks the run failed. If recovery can't verify the
previous files, or the first deployment has no manifest and needs recovery, CI stops
before uploading. Removing a folder removes its experiment on the next deployment.
For a broken release, roll back to the previous production deployment in Pages.
