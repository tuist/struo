import argparse
import hashlib
import html
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.parse import quote
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parent
STATIC = ROOT.parent / "web/priv/static"
LEGACY = "remote-builds"
ALIASES = ("tv", "player")
SHELL = b'\n<script src="/playground.js"></script>\n'


def build(source, out):
    if (source / "build.sh").is_file():
        subprocess.run(
            ["bash", "-e", "build.sh"],
            cwd=source,
            check=True,
            env={**os.environ, "OUT_DIR": str(out)},
            timeout=1200,
        )
    else:
        shutil.copytree(source / "public", out, dirs_exist_ok=True, symlinks=True)

    def read(file, default):
        path = source / file
        return path.read_text().strip() if path.exists() else default

    return {
        "title": read("title.txt", source.name.replace("-", " ").capitalize()),
        "description": read("description.txt", ""),
        "headers": json.loads(read("headers.json", "{}")),
    }


def validate(name, out, info, *, published=False):
    if not (out / "index.html").is_file() or not (out / "index.html").stat().st_size:
        raise ValueError("missing or empty index.html")
    headers = info["headers"]
    if not isinstance(headers, dict):
        raise TypeError("headers.json must be an object")
    for key, value in headers.items():
        if (
            not re.fullmatch("[a-zA-Z0-9-]+", key)
            or not isinstance(value, str)
            or not re.fullmatch("[ -~]+", value)
            or len(key + value) > 1996
        ):
            raise ValueError(f"invalid header: {key!r}")
    files = {}
    for path in sorted(out.rglob("*")):
        if (
            path.is_symlink()
            or path.name.startswith(".")
            or re.search(r'["*:<>?\\|\r\n]', path.name)
            or not (path.is_file() or path.is_dir())
        ):
            raise ValueError(f"unsupported output: {path}")
        if path.is_file():
            extra = len(SHELL) if not published and path == out / "index.html" else 0
            if path.stat().st_size + extra > 25 * 1024 * 1024:
                raise ValueError(f"file exceeds Pages limit: {path}")
            with path.open("rb") as f:
                files[path.relative_to(out).as_posix()] = hashlib.file_digest(
                    f, "sha256"
                ).hexdigest()
    if name == LEGACY and set(files) != {
        "index.html",
        "remote-builds.mp4",
        "remote-builds.png",
        "tv.png",
    }:
        raise ValueError("expected the original player and media files")
    return files


def fetch(url):
    headers = {"User-Agent": "Struo-Play/1.0 (+https://github.com/tuist/struo)"}
    return urlopen(Request(url, headers=headers), timeout=60)


def restore(origin, name, out, info):
    for file in info["files"]:
        if Path(file).is_absolute() or ".." in Path(file).parts:
            raise ValueError("unsafe recovery path")
        path = out / file
        path.parent.mkdir(parents=True, exist_ok=True)
        route = f"{name}/{file}"
        if name == LEGACY:
            route = name if file == "index.html" else file
        with fetch(f"{origin}/{quote(route)}") as response, path.open("wb") as f:
            shutil.copyfileobj(response, f)
    if validate(name, out, info, published=True) != info["files"]:
        raise ValueError(f"{name}: published files failed checksum verification")


def assemble(root, origin=None):
    dist = root / "dist"
    shutil.rmtree(dist, ignore_errors=True)
    dist.mkdir()
    manifest = {}
    previous = None
    rules = []
    entries = []
    failures = []
    for source in sorted((root / "experiments").iterdir()):
        if not source.is_dir():
            continue
        name = source.name
        valid_name = re.fullmatch("[a-z0-9][a-z0-9-]*", name) and name not in (
            *ALIASES,
            "index",
            "404",
        )
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            try:
                if not valid_name:
                    raise ValueError(f"Invalid or reserved experiment: {name!r}")
                info = build(source, out)
                info["files"] = validate(name, out, info)
            except (OSError, TypeError, ValueError, subprocess.SubprocessError) as error:
                print(f"{name}: {error}", file=sys.stderr)
                failures.append(name)
                if not origin:
                    continue
                if previous is None:
                    with fetch(f"{origin}/experiments.json") as response:
                        previous = json.load(response)
                    if LEGACY not in previous:
                        raise ValueError("incomplete production manifest")
                if not valid_name or name not in previous:
                    continue
                info = previous[name]
                shutil.rmtree(out)
                out.mkdir()
                restore(origin, name, out, info)
                print(f"Reusing published {name}")

            manifest[name] = info
            page = (out / "index.html").read_bytes().replace(SHELL, b"")
            if name == LEGACY:
                for route in ALIASES:
                    (dist / f"{route}.html").write_bytes(page)
                destination = dist / f"{name}.html"
                for file in info["files"].keys() - {"index.html"}:
                    shutil.copyfile(out / file, dist / file)
            else:
                shutil.copytree(out, dist / name)
                destination = dist / name / "index.html"
            end = re.search(rb"(?:</body>\s*)?(?:</html>\s*)?\Z", page, re.I).start()
            page = page[:end] + SHELL + page[end:]
            destination.write_bytes(page)
            info["files"]["index.html"] = hashlib.sha256(page).hexdigest()
            if info["headers"]:
                for route in (f"/{name}", f"/{name}/*"):
                    rules.append(route)
                    rules.extend(f"  {k}: {v}" for k, v in info["headers"].items())
            channel = len(entries) + 1
            screen = "/player" if name == LEGACY else f"/{name}/"
            preview = f'<img alt="" src="/{name}/preview.png">' if (dist / name / "preview.png").exists() else ""
            title = html.escape(info["title"])
            entries.append(
                f'<li><a href="/{name}" data-screen="{screen}"><b>{channel:02}</b>'
                f'{preview}<span>{title}</span><i aria-hidden="true">▶</i></a>'
                f'<a class="open-page" href="/{name}" aria-label="Open {title} page" title="Open {title} page">'
                '<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" '
                'stroke-width="2" stroke-linecap="round" stroke-linejoin="round">'
                '<path d="M14 4h6v6m0-6L10 14M9 5H4v15h15v-5"/></svg></a>'
                f'<p>{html.escape(info["description"])}</p></li>'
            )

    if LEGACY not in manifest:
        raise ValueError("refusing to drop the published player URLs")
    if sum(bool(info["headers"]) for info in manifest.values()) > 50:
        raise ValueError("more than 50 experiments with headers exceed the Pages 100-rule limit")
    for file in (
        "images/struo-mark.webp",
        "images/favicon.svg",
        "fonts/GeistMono-latin.woff2",
        "fonts/GeistPixel-Line.woff2",
    ):
        shutil.copy(STATIC / file, dist)
    for file in ("tv.css", "channels.js", "struo-play.jpg", "playground.js", "playground.css"):
        shutil.copy(ROOT / file, dist)
    (dist / "index.html").write_text(
        (ROOT / "index.html").read_text().replace("<!-- experiments -->", "\n".join(entries))
    )
    (dist / "404.html").write_text('<title>Not found</title><a href="/">Back to Struo Play</a>')
    (dist / "experiments.json").write_text(json.dumps(manifest, indent=2))
    if rules:
        (dist / "_headers").write_text("\n".join(rules) + "\n")
    return failures


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--recover", action="store_true")
    args = parser.parse_args()
    failures = assemble(ROOT, "https://struo-play.pages.dev" if args.recover else None)
    if failures:
        print(f"Failed experiments: {failures!r}", file=sys.stderr)
        if not args.recover:
            raise SystemExit(1)
        with open(os.environ["GITHUB_OUTPUT"], "a") as output:
            print("degraded=true", file=output)
