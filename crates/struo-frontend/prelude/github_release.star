# Tools that projects publish as files of a GitHub release. `struo lock` picks
# the file for each platform and records it with its checksum, so a build needs
# neither GitHub's API nor a decision.

_GITHUB_API = "https://api.github.com"
_GITHUB_RELEASE_LOCK = "tools"
_GITHUB_RELEASE_PLATFORMS = ["linux-arm64", "linux-x86_64", "macos-arm64", "macos-x86_64", "windows-arm64", "windows-x86_64"]
_GITHUB_RELEASE_NAMES_SHOWN = 12

# Spellings that contain a separator, replaced before a name is split.
_ASSET_SPELLINGS = [("x86_64", "amd64"), ("x86-64", "amd64"), ("aarch_64", "arm64"), ("x86_32", "386"), ("universal_binary", "universal")]

# Archive endings in order of preference. A name without a known ending is the
# program itself, which needs no unpacking and comes before all of them.
_ASSET_FORMATS = [(".tar.gz", "tar.gz"), (".tgz", "tar.gz"), (".tar.xz", "tar.xz"), (".txz", "tar.xz"), (".tar.zst", "tar.zst"), (".tzst", "tar.zst"), (".zip", "zip"), (".tar", "tar")]

_ASSET_OS = {
    "linux": "linux",
    "linux32": "linux",
    "linux64": "linux",
    "darwin": "macos",
    "mac": "macos",
    "macos": "macos",
    "macosx": "macos",
    "osx": "macos",
    "apple": "macos",
    "windows": "windows",
    "win": "windows",
    "win32": "windows",
    "win64": "windows",
}
_ASSET_OTHER_OS = ["aix", "android", "dragonfly", "freebsd", "haiku", "illumos", "ios", "netbsd", "openbsd", "plan9", "solaris", "sunos", "wasi", "wasm", "wasm32"]
_ASSET_ARCH = {"amd64": "x86_64", "x64": "x86_64", "arm64": "arm64", "aarch64": "arm64", "armv8": "arm64"}

# Hints that count only when a name gives no architecture: `node-win32-x64`
# is a 64-bit build.
_ASSET_WEAK_ARCH = {"64bit": "x86_64", "linux64": "x86_64", "win64": "x86_64", "32bit": "386", "linux32": "386", "win32": "386", "universal": "universal", "universal2": "universal"}
_ASSET_OTHER_ARCH = ["386", "i386", "i486", "i586", "i686", "x86", "x32"]
_ASSET_OTHER_ARCH_PREFIXES = ["arm", "loong", "mips", "powerpc", "ppc", "riscv", "s390", "sparc", "thumb"]
_ASSET_NEUTRAL = ["unknown", "pc", "gnu", "musl", "msvc", "mingw"]

def _asset_tokens(name):
    name = name.lower()
    for spelling, plain in _ASSET_SPELLINGS:
        name = name.replace(spelling, plain)
    return [token for token in "".join([c if c.isalnum() else " " for c in name.elems()]).split(" ") if token]

# What a release file's name says about it, or None for a file that is neither
# an archive Struo unpacks nor a program.
def _asset_facts(name, known):
    stem = name
    format = None
    for ending, candidate in _ASSET_FORMATS:
        if name.lower().endswith(ending):
            stem = name[:-len(ending)]
            format = candidate
            break
    if format == None:
        if name.lower().endswith(".exe"):
            stem = name[:-4]
        elif "." in name:
            # `tool-1.2.0-linux-amd64` is a program and `tool.sha256` is not.
            ending = _asset_tokens(name[name.rfind("."):])
            if not any([token in _ASSET_OS or token in _ASSET_ARCH for token in ending]):
                return None
    os = ""
    arch = ""
    weak = ""
    other = False
    extra = []
    tokens = _asset_tokens(stem)
    for token in tokens:
        letters = token.rstrip("0123456789")
        system = _ASSET_OS.get(token) or (_ASSET_OS.get(letters) if letters in ["darwin", "macos", "osx"] else None)
        if token in _ASSET_ARCH:
            arch = arch or _ASSET_ARCH[token]
        elif token in _ASSET_OTHER_OS or token in _ASSET_OTHER_ARCH or any([token.startswith(prefix) for prefix in _ASSET_OTHER_ARCH_PREFIXES]):
            other = True
        elif not system and token not in _ASSET_WEAK_ARCH and token not in _ASSET_NEUTRAL and token not in known and not token.isdigit():
            extra.append(token)
        if system:
            os = os or system
        if token in _ASSET_WEAK_ARCH:
            weak = _ASSET_WEAK_ARCH[token]
    if weak == "386" and not arch:
        other = True
    if format == None and not name.lower().endswith(".exe") and not os:
        return None
    if name.lower().endswith(".exe"):
        os = os or "windows"
    return {"name": name, "format": format, "os": os, "arch": arch, "weak": weak, "other": other, "musl": "musl" in tokens or "alpine" in tokens, "gnu": "gnu" in tokens or "mingw" in tokens, "extra": sorted(extra)}

def _asset_rank(facts, os, arch):
    if facts["other"]:
        return None
    if facts["arch"]:
        if facts["arch"] != arch:
            return None
        fit = 0
    elif facts["weak"]:
        if facts["weak"] not in [arch, "universal"]:
            return None
        fit = 1
    elif arch == "x86_64" or os == "macos":
        # Older projects name an architecture only when it is not x86-64.
        fit = 2
    else:
        return None

    # Struo itself needs glibc on Linux, so every machine that builds has it,
    # while a program linked to musl may not start there.
    libc = (os == "linux" and facts["musl"]) or (os == "windows" and facts["gnu"])
    formats = [None] + [format for _, format in _ASSET_FORMATS]
    return (fit, 1 if libc else 0, len(facts["extra"]), formats.index(facts["format"]), len(facts["name"]), facts["name"])

def _asset_matches(name, pattern):
    parts = pattern.split("*")
    if len(parts) == 1:
        return name == pattern
    if not name.startswith(parts[0]) or not name.endswith(parts[-1]) or len(name) < len(parts[0]) + len(parts[-1]):
        return False
    rest = name[len(parts[0]):len(name) - len(parts[-1])]
    for part in parts[1:-1]:
        at = rest.find(part)
        if at < 0:
            return False
        rest = rest[at + len(part):]
    return True

def _names_shown(names):
    shown = ", ".join(names[:_GITHUB_RELEASE_NAMES_SHOWN])
    return shown + (" and " + str(len(names) - _GITHUB_RELEASE_NAMES_SHOWN) + " more" if len(names) > _GITHUB_RELEASE_NAMES_SHOWN else "") if names else "none"

# The file of a release for each requested platform, by platform. Platforms the
# release has no file for are left out.
def _select_release_assets(names, platforms, patterns, known):
    selected = {}
    for platform in platforms:
        os, arch = platform.split("-", 1)
        if platform in patterns:
            matches = [name for name in names if _asset_matches(name, patterns[platform])]
            if len(matches) != 1:
                _diagnostic_fail("github_release.asset", "assets", "`" + patterns[platform] + "` matches " + str(len(matches)) + " files of the release for " + platform + ", not one", "Name one of its files: " + _names_shown(matches or names))
            facts = _asset_facts(matches[0], known)
            selected[platform] = {"name": matches[0], "format": facts["format"] if facts else None}
            continue
        candidates = [facts for facts in [_asset_facts(name, known) for name in names if "*" not in patterns or _asset_matches(name, patterns["*"])] if facts]

        # Only when no file names a system is one without a name for them all.
        named = any([facts["os"] for facts in candidates])
        ranked = sorted([(_asset_rank(facts, os, arch) if named else (0, 0, len(facts["extra"]), 0, len(facts["name"]), facts["name"]), facts["extra"], facts["format"]) for facts in candidates if (facts["os"] == os if named else not facts["other"] and not facts["arch"]) and (not named or _asset_rank(facts, os, arch) != None)])
        if not ranked:
            continue
        rank, extra, format = ranked[0]
        rivals = [other for other, words, _ in ranked if other[:3] == rank[:3] and words != extra]
        if extra and rivals:
            _diagnostic_fail("github_release.ambiguous_asset", "assets", "The release has several files for " + platform + ": " + _names_shown([rank[-1]] + [other[-1] for other in rivals]), "Set assets = {\"*\": \"<pattern>\"} so that one kind of file is left, with `*` for the parts that differ.")
        selected[platform] = {"name": rank[-1], "format": format}
    return selected

def _tool_file_name(path, os):
    name = path.rsplit("/", 1)[-1]
    if os == "windows":
        for ending in [".exe", ".cmd", ".bat"]:
            if name.lower().endswith(ending):
                return name[:-len(ending)]
    return name

# Where an unpacked release keeps its programs: how many leading directories
# only wrap the content, and the path of each program below them.
def _release_layout(entries, names, os, known):
    strip = 0
    if entries and all(["/" in entry for entry in entries]):
        top = entries[0].split("/", 1)[0]
        if top != "bin" and all([entry.split("/", 1)[0] == top for entry in entries]):
            strip = 1
    paths = [entry.split("/", strip)[-1] for entry in entries]
    found = []
    for name in names:
        exact = [path for path in paths if _tool_file_name(path, os) == name]

        # Some archives name the program after the platform, as in
        # `yq_linux_amd64`.
        loose = [path for path in paths if _tool_file_name(path, os).startswith(name) and _asset_facts(_tool_file_name(path, os), known + _asset_tokens(name)) and not _asset_facts(_tool_file_name(path, os), known + _asset_tokens(name))["extra"]]
        ranked = sorted([(path.count("/"), 0 if path.lower().endswith(".exe") else 1, path) for path in exact or loose])
        if not ranked:
            return {"missing": name, "paths": paths}
        found.append(ranked[0][-1])
    return {"strip_components": strip, "executables": found}

def _github_release_attr(ctx, name, default):
    value = (ctx.get("attr") or {}).get(name)
    return default if value == None or value == "" or value == [] or value == {} else value

# The declaration in one record, checked, for the resolver and its callbacks.
def _github_release_spec(ctx):
    repository = _github_release_attr(ctx, "repository", "")
    parts = repository.split("/")
    if len(parts) != 2 or not all([part and all([c.isalnum() or c in "-_." for c in part.elems()]) and part not in [".", ".."] for part in parts]):
        _diagnostic_fail("github_release.repository", "repository", "`" + repository + "` is not a GitHub repository", "Write it as owner/name, such as astral-sh/ruff.")
    platforms = _github_release_attr(ctx, "platforms", [])
    patterns = _github_release_attr(ctx, "assets", {})
    for platform in platforms + [key for key in patterns if key != "*"]:
        if platform not in _GITHUB_RELEASE_PLATFORMS:
            _diagnostic_fail("github_release.platform", "platforms", "Unknown platform `" + platform + "`", "Use one of: " + ", ".join(_GITHUB_RELEASE_PLATFORMS))
    version = _github_release_attr(ctx, "version", "")
    if version == "latest":
        _diagnostic_fail("github_release.version", "version", "`latest` is not a version", "Leave version out. `struo lock` then pins the newest release, and `struo lock --update " + ctx["label"]["name"] + "` moves it.")
    api = _github_release_attr(ctx, "api_url", _GITHUB_API).rstrip("/")
    return {
        "name": ctx["label"]["name"],
        "repository": repository,
        "source": ("https://github.com/" + repository) if api == _GITHUB_API else api + "/repos/" + repository,
        "version": version,
        "platforms": sorted(platforms),
        "assets": patterns,
        "executables": _github_release_attr(ctx, "executables", [ctx["label"]["name"]]),
        "token_env": _github_release_attr(ctx, "token_env", ""),
        "api": api,
    }

def _release_tag_matches(tag, version):
    return not version or tag == version or tag == "v" + version

# Why pins do not fit the declaration, or None when they do.
def _github_release_mismatch(spec, tables):
    if not tables:
        return "it has no version of `" + spec["name"] + "`"
    if len(tables) != 1:
        return "it pins several versions of `" + spec["name"] + "`"
    tag = tables.keys()[0]
    pin = tables[tag]
    if pin.get("source") != spec["source"]:
        return "`" + spec["name"] + "` now comes from " + spec["source"]
    if not _release_tag_matches(tag, spec["version"]):
        return "it pins `" + spec["name"] + "` " + tag + " and struo.star asks for " + spec["version"]
    platforms = pin.get("platforms") or {}
    if [platform for platform in spec["platforms"] if platform not in platforms] or (spec["platforms"] and len(platforms) != len(spec["platforms"])):
        return "the platforms of `" + spec["name"] + "` changed"
    for platform, facts in platforms.items():
        if any([field not in facts for field in ["asset", "url", "sha256", "executables"]]) or platform not in _GITHUB_RELEASE_PLATFORMS:
            return "its entry for " + platform + " is incomplete"
        pattern = spec["assets"].get(platform, spec["assets"].get("*", "*"))
        if not _asset_matches(facts["asset"], pattern) or facts["url"].startswith(spec["api"] + "/repos/") != bool(spec["token_env"]):
            return "the file of `" + spec["name"] + "` for " + platform + " changed"
        names = [_tool_file_name(path, platform.split("-")[0]) for path in facts["executables"]]
        if len(names) != len(spec["executables"]) or not all([name.startswith(wanted) for name, wanted in zip(names, spec["executables"])]):
            return "the executables of `" + spec["name"] + "` changed"
    return None

def _github_release_proposal(spec, tables, notes = []):
    return {"name": spec["name"] + "_lock", "kind": "lock_proposal", "attrs": {"files": struo_lock_files([(spec["name"], tag, fields) for tag, fields in tables.items()]), "notes": notes}}

# GitHub allows few anonymous requests an hour, so `struo lock` signs in when
# the environment already holds a token. Only GitHub itself gets that token.
def _github_release_authorization(spec):
    if spec["token_env"]:
        return "Bearer " + spec["token_env"]
    if spec["api"] == _GITHUB_API:
        for name in ["GITHUB_TOKEN", "GH_TOKEN"]:
            if host_env(name):
                return "Bearer " + name
    return ""

def _github_release_resolver(ctx):
    spec = _github_release_spec(ctx)
    pins = struo_lock_read(ctx, _GITHUB_RELEASE_LOCK, spec["name"]) or {}
    tables = pins.get(spec["name"]) or {}
    locking = struo_lock_request(ctx)
    if locking == None:
        depth = len([part for part in ctx["label"]["package"].split("/") if part])
        return {
            "targets": [],
            "attrs": {"_pins": _json_encode(tables)},
            "owner_srcs": ["../" * depth + struo_lock_path(ctx, _GITHUB_RELEASE_LOCK) + "/" + spec["name"] + ".toml"] if tables else [],
        }
    if not locking["update"] and _github_release_mismatch(spec, tables) == None:
        return {"targets": [_github_release_proposal(spec, tables)]}
    version = spec["version"]
    for item in locking["update"]:
        _, _, asked = item.partition("@")
        if asked and version and not _release_tag_matches(asked, version) and not _release_tag_matches(version, asked):
            _diagnostic_fail("lock.update", "version", "`" + spec["name"] + "` cannot move to " + asked + ", because struo.star asks for " + version, "Change version in struo.star and run `struo lock`.")
        version = asked or version
    if version:
        tags = [version] + (["v" + version] if version[0].isdigit() else [])
        paths = ["tags/" + tag.replace("/", "%2F") for tag in tags]
    else:
        paths = ["latest"]
    authorization = _github_release_authorization(spec)
    lookups = [{
        "name": spec["name"] + "_release" + (str(index) if index else ""),
        "kind": "github_release_metadata",
        "attrs": {"url": spec["api"] + "/repos/" + spec["repository"] + "/releases/" + path, "refresh": locking["refresh"], "authorization": authorization},
    } for index, path in enumerate(paths)]
    proposal = spec["name"] + "_lock"
    references = ["./" + lookup["name"] for lookup in lookups]
    return {
        "targets": lookups,
        "roots": ["./" + proposal],
        "deferred": [defer_graph(
            key = spec["name"] + "_select",
            after = references,
            read = {reference: ["body", "response.json"] for reference in references},
            implementation = "github_release_select",
            promises = {proposal: "lock_proposal"},
            args = {"spec": spec, "version": version, "previous": tables, "refresh": locking["refresh"], "authorization": authorization},
        )],
    }

def _github_release_unanswered(spec, answer, authorization):
    status = answer.get("http_status")
    if status in [403, 429]:
        variable = spec["token_env"] or ("GITHUB_TOKEN" if spec["api"] == _GITHUB_API else "")
        repair = "Set " + variable + " to a GitHub token for a higher limit, or wait and run `struo lock` again." if variable and not authorization else "Wait and run `struo lock` again."
        _diagnostic_fail("github_release.request_limit", "repository", "GitHub's request limit is used up, so `struo lock` cannot look up " + spec["repository"], repair)
    _diagnostic_fail("github_release.unavailable", "repository", "Looking up " + spec["repository"] + " failed: " + ("HTTP status " + str(status) if status else "the connection had a " + answer["error_kind"] + " error"), "Check " + spec["api"] + " and run `struo lock` again.")

def github_release_select(ctx):
    args = ctx["args"]
    spec = args["spec"]
    release = None
    for reference in ctx["after"]:
        files = ctx["inputs"][reference][0]["files"]
        answer = json_decode(files["response.json"])
        if answer["status"] == "error":
            _github_release_unanswered(spec, answer, args["authorization"])
        if release == None and answer["status"] == "found":
            release = json_decode(files["body"])
    if release == None:
        what = "release " + args["version"] if args["version"] else "release"
        _diagnostic_fail("github_release.not_found", "version" if args["version"] else "repository", spec["repository"] + " has no " + what + " that this request can see", "Check the name on " + spec["source"] + "/releases" + ("." if spec["token_env"] else ". For a private repository, set token_env to the environment variable that holds a token."))
    tag = release["tag_name"]
    files = {asset["name"]: asset for asset in release["assets"] if asset.get("state", "uploaded") == "uploaded"}
    known = _unique(_asset_tokens(spec["repository"]) + _asset_tokens(tag) + ["v" + token for token in _asset_tokens(tag)] + _asset_tokens(spec["name"]) + [token for name in spec["executables"] for token in _asset_tokens(name)])
    platforms = spec["platforms"] or _GITHUB_RELEASE_PLATFORMS
    selected = _select_release_assets(sorted(files), platforms, spec["assets"], known)
    missing = [platform for platform in platforms if platform not in selected]
    if not selected or (spec["platforms"] and missing):
        _diagnostic_fail("github_release.no_asset", "assets", spec["repository"] + " " + tag + " has no file Struo recognizes for " + ", ".join(missing), "Set assets to the file for each platform, such as {\"" + missing[0] + "\": \"<name>\"}. Its files: " + _names_shown(sorted(files)))
    pins = {}
    inspected = {}
    targets = {}
    for platform, choice in selected.items():
        asset = files[choice["name"]]
        os = platform.split("-")[0]
        digest = asset.get("digest") or ""
        sha256 = digest[len("sha256:"):] if digest.startswith("sha256:") else ""
        pins[platform] = {"asset": choice["name"], "url": asset["url"] if spec["token_env"] else asset["browser_download_url"], "sha256": sha256}
        if choice["format"] == None:
            if len(spec["executables"]) != 1:
                _diagnostic_fail("github_release.executables", "executables", "`" + choice["name"] + "` is one program, not an archive with " + ", ".join(spec["executables"]), "List one name in executables.")
            pins[platform]["executables"] = [spec["executables"][0] + (".exe" if os == "windows" else "")]
        if choice["format"] != None or not sha256:
            name = spec["name"] + "_file_" + content_sha256(choice["name"])[:16]
            targets[name] = {
                "name": name,
                "kind": "github_release_asset",
                "attrs": {
                    "url": pins[platform]["url"],
                    "sha256": sha256,
                    "format": choice["format"] or "",
                    "refresh": args["refresh"],
                    "authorization": args["authorization"] if spec["token_env"] else "",
                },
            }
            inspected[platform] = name
    next_args = dict(args, tag = tag, pins = pins, inspected = inspected, known = known, missing = missing, unusable = {}, pending = sorted(targets))
    return dict(_github_release_next(next_args), targets = [targets[name] for name in sorted(targets)]) if targets else {"targets": [_github_release_locked(next_args)], "deferred": []}

# Reads one archive at a time, because a toolchain can hold so many files that
# the listings for all platforms together pass the limit of one evaluation.
def _github_release_next(args):
    reference = "./" + args["pending"][0]
    return {
        "targets": [],
        "deferred": [defer_graph(
            key = args["spec"]["name"] + "_inspect_" + str(len(args["pending"])),
            after = [reference],
            read = {reference: ["response.json"]},
            implementation = "github_release_inspect",
            promises = {args["spec"]["name"] + "_lock": "lock_proposal"},
            args = args,
        )],
    }

def github_release_inspect(ctx):
    args = ctx["args"]
    spec = args["spec"]
    found = {output["output"].rsplit("/", 1)[-1]: output for output in ctx["inputs"][ctx["after"][0]]}
    unusable = args["unusable"]
    for platform, name in args["inspected"].items():
        if name != args["pending"][0]:
            continue
        pin = args["pins"][platform]
        if not pin["sha256"]:
            pin["sha256"] = json_decode(found["response"]["files"]["response.json"])["sha256"]
        if "files" not in found:
            continue
        layout = _release_layout(found["files"]["entries"], spec["executables"], platform.split("-")[0], args["known"])
        if "missing" in layout:
            unusable[platform] = [pin["asset"], layout]
            continue
        if layout["strip_components"]:
            pin["strip_components"] = layout["strip_components"]
        pin["executables"] = layout["executables"]
    if len(args["pending"]) > 1:
        return _github_release_next(dict(args, pending = args["pending"][1:]))
    if unusable and (spec["platforms"] or len(unusable) == len(args["pins"])):
        asset, layout = unusable[sorted(unusable)[0]]
        _diagnostic_fail("github_release.executables", "executables", "`" + asset + "` holds no program called `" + layout["missing"] + "`", "Set executables to the programs you need. The archive holds: " + _names_shown(layout["paths"]))
    pins = {platform: pin for platform, pin in args["pins"].items() if platform not in unusable}
    return {"targets": [_github_release_locked(dict(args, pins = pins, missing = sorted(args["missing"] + unusable.keys())))], "deferred": []}

def _github_release_locked(args):
    spec = args["spec"]
    tag = args["tag"]
    before = (args["previous"].get(tag) or {}).get("platforms") or {}
    for platform, pin in args["pins"].items():
        old = before.get(platform) or {}
        if old.get("asset") == pin["asset"] and old.get("sha256") != pin["sha256"] and args["previous"][tag].get("source") == spec["source"]:
            _diagnostic_fail("lock.checksum", "lock", "`" + pin["asset"] + "` of " + spec["repository"] + " " + tag + " no longer has the pinned checksum", "Someone replaced a published file. Find out why before you delete the pin and run `struo lock`.")
    notes = [spec["repository"] + " " + tag + " has no build for " + ", ".join(args["missing"]) + "."] if args["missing"] else []
    return _github_release_proposal(spec, {tag: {"source": spec["source"], "platforms": args["pins"]}}, notes)

_GITHUB_JSON = {"accept": "application/vnd.github+json", "user-agent": "struo", "x-github-api-version": "2022-11-28"}
_GITHUB_FILE = {"accept": "application/octet-stream", "user-agent": "struo"}

def _github_authorization(authorization):
    return {"authorization_env": authorization} if authorization else {}

def _github_release_metadata_impl(ctx):
    attrs = ctx["attr"]
    authorization = attrs.get("authorization") or ""
    fetch_response(
        url = attrs["url"],
        destination = declare_output("response"),
        trust_identity = "github-release.v1:" + (authorization or "anonymous"),
        refresh_identity = attrs["refresh"],
        max_bytes = 15 * 1024 * 1024,
        request_headers = _GITHUB_JSON,
        allow_not_found = True,
        capture_errors = True,
        follow_redirects = True,
        display_name = "Look up " + attrs["url"],
        **_github_authorization(authorization)
    )
    return {}

github_release_metadata = target_kind(
    docs = "What GitHub says about one release. `struo lock` generates it; builds never do.",
    attrs = [
        attr("url", "string", required = True, docs = "API address of the release.", configurable = False),
        attr("refresh", "string", required = True, docs = "Identity of this observation.", configurable = False),
        attr("authorization", "string", docs = "Authorization scheme and the environment variable that holds the token.", configurable = False),
    ],
    providers = ["github_release_metadata"],
    verbs = [verb("build", [])],
    examples = [example("github-release-lookup", name = "What `struo lock` reads from GitHub", use_when = "See what `struo lock` looks up for a github_release target.")],
    impl = _github_release_metadata_impl,
)

def _github_release_asset_impl(ctx):
    attrs = ctx["attr"]
    authorization = attrs.get("authorization") or ""
    format = attrs.get("format") or None
    if attrs.get("sha256"):
        download(urls = [attrs["url"]], integrity = {"sha256": attrs["sha256"]}, extract = format, destination = declare_output("files"), request_headers = _GITHUB_FILE, **_github_authorization(authorization))
        return {}
    response = declare_output("response")
    fetch_response(
        url = attrs["url"],
        destination = response,
        trust_identity = "github-release.v1:" + (authorization or "anonymous"),
        refresh_identity = attrs["refresh"],
        max_bytes = 4 * 1024 * 1024 * 1024,
        record_sha256 = True,
        request_headers = _GITHUB_FILE,
        follow_redirects = True,
        **_github_authorization(authorization)
    )
    if format:
        extract_archive(source = response + "/body", destination = declare_output("files"), format = format)
    return {}

github_release_asset = target_kind(
    docs = "One file of a GitHub release, unpacked so `struo lock` can record its checksum and programs. Builds never generate it.",
    attrs = [
        attr("url", "string", required = True, docs = "Address of the file.", configurable = False),
        attr("sha256", "string", docs = "Checksum GitHub publishes for the file. Without one, `struo lock` computes it.", configurable = False),
        attr("format", "string", docs = "Archive format, or empty for a program.", configurable = False),
        attr("refresh", "string", required = True, docs = "Identity of this observation.", configurable = False),
        attr("authorization", "string", docs = "Authorization scheme and the environment variable that holds the token.", configurable = False),
    ],
    providers = ["github_release_asset"],
    verbs = [verb("build", [])],
    examples = [example("github-release-lookup", name = "What `struo lock` reads from GitHub", use_when = "See what `struo lock` unpacks for a github_release target.")],
    impl = _github_release_asset_impl,
)

def _github_release_impl(ctx):
    spec = _github_release_spec(ctx)
    tables = json_decode(ctx["attr"].get("_pins") or "{}")
    mismatch = _github_release_mismatch(spec, tables)
    if mismatch:
        struo_lock_stale(ctx, _GITHUB_RELEASE_LOCK, mismatch + ".")
    tag = tables.keys()[0]
    platforms = tables[tag]["platforms"]
    machine = execution_platform()
    if machine == None:
        _diagnostic_fail("github_release.unknown_platform", None, "Struo does not know which platform the selected provider runs commands on, so it cannot choose a file of `" + spec["name"] + "`", "Declare it in struo.star: use_infrastructure(execution = {..., \"properties\": {\"platform\": {\"OSFamily\": \"linux\", \"Arch\": \"x86_64\"}}}).")
    platform = machine["os"] + "-" + machine["arch"]
    pin = platforms.get(platform)
    if pin == None:
        _diagnostic_fail("github_release.no_asset", "assets", spec["repository"] + " " + tag + " has no file for " + platform + "; struo.lock pins " + ", ".join(sorted(platforms)), "Set assets = {\"" + platform + "\": \"<name>\"} if the release has one, and run `struo lock`.")
    root = declare_output("root")
    facts = _asset_facts(pin["asset"], [])
    format = facts["format"] if facts else None
    download(
        urls = [pin["url"]],
        integrity = {"sha256": pin["sha256"]},
        extract = format,
        strip_components = pin.get("strip_components", 0),
        executables = pin["executables"],
        destination = root,
        request_headers = _GITHUB_FILE,
        display_name = "Fetch " + spec["name"] + " " + tag,
        presentation = _action_metadata(package = _action_package("github", spec["repository"], version = tag, digest = "sha256:" + pin["sha256"]), platforms = [_action_platform("struo", platform, usage = "execution")]),
        **_github_authorization("Bearer " + spec["token_env"] if spec["token_env"] else "")
    )
    executables = {name: root + "/" + path for name, path in zip(spec["executables"], pin["executables"])}
    provider = _struo_executable_fields(executables.values()[0], runtime_files = [root], os = machine["os"], architecture = machine["arch"])
    provider.update({
        "label_id": ctx["label"]["id"],
        "artifact_root": root,
        "tool_executables": executables,
        "default_output": root,
    })
    return provider

github_release = target_kind(
    docs = "A tool from the files of a GitHub release. `struo lock` pins the version, and the file and checksum for each platform; builds download exactly that file.",
    attrs = [
        attr("repository", "string", required = True, docs = "GitHub repository as owner/name.", configurable = False),
        attr("version", "string", docs = "Release to use, as its tag with or without a leading `v`. Without it, `struo lock` pins the newest release and keeps it until `struo lock --update`.", configurable = False),
        attr("executables", "list<string>", docs = "Programs to use, without `.exe`. Defaults to the target's name.", configurable = False),
        attr("assets", "map<string, string>", default = "{}", docs = "Release file for a platform such as `macos-arm64`, when Struo picks none or the wrong one. The key `*` narrows the choice for every platform. `*` in a file name matches anything.", configurable = False),
        attr("platforms", "list<string>", default = "[]", docs = "Platforms to pin, of " + ", ".join(["`" + platform + "`" for platform in _GITHUB_RELEASE_PLATFORMS]) + ". By default, every one the release has a file for.", configurable = False),
        attr("token_env", "string", docs = "Environment variable that holds a GitHub token, for a private repository. Struo reads it when it downloads and never stores it.", configurable = False),
        attr("api_url", "string", docs = "API address of a GitHub Enterprise server, such as https://github.example.com/api/v3.", configurable = False),
        attr("_pins", "string", docs = "Set by the resolver: what struo.lock holds for this tool.", configurable = False),
    ],
    providers = ["artifact", "struo_executable"],
    verbs = [verb("build", ["default", "artifact"])],
    examples = [example("github-release-minimal", name = "Tool from a GitHub release", use_when = "A step needs a program that its project publishes on GitHub.")],
    lock = _GITHUB_RELEASE_LOCK,
    lock_per_target = True,
    resolver = _github_release_resolver,
    impl = _github_release_impl,
)
