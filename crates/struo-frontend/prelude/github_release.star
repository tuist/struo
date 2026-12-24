# Tools that projects publish as files of a GitHub release. `struo lock` picks
# the file for each platform and records it with its checksum, so a build needs
# neither GitHub's API nor a decision.

_GITHUB_API = "https://api.github.com"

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
        if platform not in _RELEASE_PLATFORMS:
            _diagnostic_fail("github_release.platform", "platforms", "Unknown platform `" + platform + "`", "Use one of: " + ", ".join(_RELEASE_PLATFORMS))
    version = _github_release_attr(ctx, "version", "")
    if version == "latest":
        _diagnostic_fail("github_release.version", "version", "`latest` is not a version", "Leave version out. `struo lock` then pins the newest release, and `struo lock --update " + ctx["label"]["name"] + "` moves it.")
    api = _github_release_attr(ctx, "api_url", _GITHUB_API).rstrip("/")
    return {
        "kind": "github_release",
        "name": ctx["label"]["name"],
        "title": repository,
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
    mismatch = _release_mismatch(spec, tables)
    if mismatch:
        return mismatch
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
        pattern = spec["assets"].get(platform, spec["assets"].get("*", "*"))
        if not _asset_matches(facts["asset"], pattern) or facts["url"].startswith(spec["api"] + "/repos/") != bool(spec["token_env"]):
            return "the file of `" + spec["name"] + "` for " + platform + " changed"
    return None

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
    tables = _release_tables(ctx, spec)
    locking = struo_lock_request(ctx)
    if locking == None:
        return _release_locked_attrs(ctx, spec, tables)
    if not locking["update"] and _github_release_mismatch(spec, tables) == None:
        return {"targets": [_release_proposal(spec, tables)]}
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
    platforms = spec["platforms"] or _RELEASE_PLATFORMS
    selected = _select_release_assets(sorted(files), platforms, spec["assets"], known)
    missing = [platform for platform in platforms if platform not in selected]
    if not selected or (spec["platforms"] and missing):
        _diagnostic_fail("github_release.no_asset", "assets", spec["repository"] + " " + tag + " has no file Struo recognizes for " + ", ".join(missing), "Set assets to the file for each platform, such as {\"" + missing[0] + "\": \"<name>\"}. Its files: " + _names_shown(sorted(files)))
    pins = {}
    for platform, choice in selected.items():
        asset = files[choice["name"]]
        digest = asset.get("digest") or ""
        pins[platform] = {
            "asset": choice["name"],
            "url": asset["url"] if spec["token_env"] else asset["browser_download_url"],
            "sha256": digest[len("sha256:"):] if digest.startswith("sha256:") else "",
        }
    return _release_pin(spec, tag, pins, previous = args["previous"], refresh = args["refresh"], missing = missing, authorization = args["authorization"] if spec["token_env"] else "", known = known)

_GITHUB_JSON = {"accept": "application/vnd.github+json", "user-agent": "struo", "x-github-api-version": "2022-11-28"}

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
        **_release_authorization(authorization)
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

def _github_release_impl(ctx):
    spec = _github_release_spec(ctx)
    tables = json_decode(ctx["attr"].get("_pins") or "{}")
    mismatch = _github_release_mismatch(spec, tables)
    if mismatch:
        struo_lock_stale(ctx, _RELEASE_LOCK, mismatch + ".")
    return _release_provider(
        ctx,
        spec,
        tables,
        repair = "Set assets = {\"<platform>\": \"<name>\"} if the release has one, and run `struo lock`.",
        authorization = "Bearer " + spec["token_env"] if spec["token_env"] else "",
        package = {"ecosystem": "github", "name": spec["repository"]},
    )

github_release = target_kind(
    docs = "A tool from the files of a GitHub release. `struo lock` pins the version, and the file and checksum for each platform; builds download exactly that file.",
    attrs = [
        attr("repository", "string", required = True, docs = "GitHub repository as owner/name.", configurable = False),
        attr("version", "string", docs = "Release to use, as its tag with or without a leading `v`. Without it, `struo lock` pins the newest release and keeps it until `struo lock --update`.", configurable = False),
        attr("executables", "list<string>", docs = "Programs to use, without `.exe`. Defaults to the target's name.", configurable = False),
        attr("assets", "map<string, string>", default = "{}", docs = "Release file for a platform such as `macos-arm64`, when Struo picks none or the wrong one. The key `*` narrows the choice for every platform. `*` in a file name matches anything.", configurable = False),
        attr("platforms", "list<string>", default = "[]", docs = "Platforms to pin, of " + ", ".join(["`" + platform + "`" for platform in _RELEASE_PLATFORMS]) + ". By default, every one the release has a file for.", configurable = False),
        attr("token_env", "string", docs = "Environment variable that holds a GitHub token, for a private repository. Struo reads it when it downloads and never stores it.", configurable = False),
        attr("api_url", "string", docs = "API address of a GitHub Enterprise server, such as https://github.example.com/api/v3.", configurable = False),
        attr("_pins", "string", docs = "Set by the resolver: what struo.lock holds for this tool.", configurable = False),
    ],
    providers = ["artifact", "struo_executable"],
    verbs = [verb("build", ["default", "artifact"])],
    examples = [example("github-release-minimal", name = "Tool from a GitHub release", use_when = "A step needs a program that its project publishes on GitHub.")],
    lock = _RELEASE_LOCK,
    lock_per_target = True,
    resolver = _github_release_resolver,
    impl = _github_release_impl,
)
