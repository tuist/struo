# Tools that projects publish on a site of their own. The declaration names the
# file for each platform, and `struo lock` records its checksum and programs.

# Endings of files that are neither a program nor an archive Struo unpacks.
_HTTP_RELEASE_UNREADABLE = [".7z", ".bz2", ".deb", ".dmg", ".gz", ".jar", ".msi", ".pkg", ".rpm", ".xz", ".zst"]

# The name of the file an address leads to. Some sites have it in the query, as
# in `download?version=1.2.0&file=tool.zip`.
def _http_release_file_name(url):
    address, _, query = url.partition("#")[0].partition("?")
    name = address.partition("://")[2].partition("/")[2].rsplit("/", 1)[-1]
    asked = [value for value in [part.partition("=")[2].rsplit("/", 1)[-1] for part in query.split("&")] if _release_format(value)]
    return asked[0] if asked and not _release_format(name) else name

# An address of the declaration with its placeholders filled in.
def _http_release_address(attribute, address, values):
    url = address
    for placeholder, value in values.items():
        url = url.replace(placeholder, value)
    if not (url.startswith("https://") or url.startswith("http://")) or "{" in url or "}" in url:
        _diagnostic_fail("http_release.url", attribute, "`" + address + "` is not an address Struo can download", "Write the whole https:// address. Only " + " and ".join(values) + " " + ("is" if len(values) == 1 else "are") + " replaced, so write the rest in full.")
    return url

# The declaration in one record, checked, for the resolver and the build.
def _http_release_spec(ctx):
    attrs = ctx.get("attr") or {}
    name = ctx["label"]["name"]
    version = attrs["version"]
    if not version or version == "latest":
        _diagnostic_fail("http_release.version", "version", "`" + version + "` is not a version", "Write the version to use, such as 1.2.0.")
    urls = attrs["urls"]
    if not urls:
        _diagnostic_fail("http_release.urls", "urls", "`" + name + "` has no address to download from", "Set urls = {\"linux-x86_64\": \"https://...\"}, with one entry per platform.")
    files = {}

    # `*` sorts before every platform, so a platform's own address wins.
    for key in sorted(urls):
        if key != "*" and key not in _RELEASE_PLATFORMS:
            _diagnostic_fail("http_release.platform", "urls", "Unknown platform `" + key + "`", "Use `*` for a file that runs everywhere, or one of: " + ", ".join(_RELEASE_PLATFORMS))
        url = _http_release_address("urls", urls[key], {"{version}": version})
        asset = _http_release_file_name(url)
        if _release_format(asset) == None and any([asset.lower().endswith(ending) for ending in _HTTP_RELEASE_UNREADABLE]):
            _diagnostic_fail("http_release.format", "urls", "Struo cannot unpack `" + asset + "`", "Use a plain program or one of these archives: " + ", ".join([ending for ending, _ in _ASSET_FORMATS]))
        for platform in _RELEASE_PLATFORMS if key == "*" else [key]:
            files[platform] = {"asset": asset or name, "url": url}
            if attrs.get("checksums"):
                files[platform]["checksums"] = _http_release_address("checksums", attrs["checksums"], {"{version}": version, "{url}": url})
    return {
        "kind": "http_release",
        "name": name,
        "title": name,
        "source": "",
        "version": version,
        "files": files,
        "platforms": sorted([key for key in urls if key != "*"]),
        "executables": attrs.get("executables") or [name],
    }

# Why pins do not fit the declaration, or None when they do.
def _http_release_mismatch(spec, tables):
    mismatch = _release_mismatch(spec, tables)
    if mismatch:
        return mismatch
    version = tables.keys()[0]
    if version != spec["version"]:
        return "it pins `" + spec["name"] + "` " + version + " and struo.star asks for " + spec["version"]
    platforms = tables[version].get("platforms") or {}
    if not platforms or [platform for platform in spec["platforms"] if platform not in platforms]:
        return "the platforms of `" + spec["name"] + "` changed"
    for platform, facts in platforms.items():
        file = spec["files"].get(platform) or {}
        if facts["url"] != file.get("url"):
            return "the address of `" + spec["name"] + "` for " + platform + " changed"
        if facts.get("checksums") != file.get("checksums"):
            return "the published checksums of `" + spec["name"] + "` for " + platform + " changed"
    return None

_CHECKSUM_ALGORITHMS = {64: "sha256", 128: "sha512"}

def _is_checksum(word):
    return len(word) in _CHECKSUM_ALGORITHMS and all([c in "0123456789abcdefABCDEF" for c in word.elems()])

# The checksum that a project publishes for the file at `url`, by algorithm.
# Projects list all files of a version as `<checksum>  <name>` or
# `SHA256 (<name>) = <checksum>`, or put the bare checksum next to each file.
def _published_checksum(text, checksums, url, asset):
    bare = {}
    named = []
    for line in text.splitlines():
        words = line.replace("(", " ").replace(")", " ").split()
        digests = [word.lower() for word in words if _is_checksum(word)]
        if len(digests) != 1:
            continue
        names = [word.lstrip("*").rstrip(":").removeprefix("./") for word in words if not _is_checksum(word) and word not in ["-", "*-"]]
        if names:
            named.append((digests[0], names))
        else:
            bare[digests[0]] = True
    matches = [(digest, name) for digest, names in named for name in names if name.rsplit("/", 1)[-1] == asset]

    # A list can hold a file of the same name for each platform, in directories.
    digests = _unique([digest for digest, name in matches if url.partition("?")[0].endswith("/" + name)]) or _unique([digest for digest, _ in matches]) or ([] if named else bare.keys())
    for length, algorithm in _CHECKSUM_ALGORITHMS.items():
        fitting = [digest for digest in digests if len(digest) == length]
        if len(fitting) == 1:
            return {algorithm: fitting[0]}
        if fitting:
            _diagnostic_fail("http_release.checksums", "checksums", checksums + " has several checksums for `" + asset + "`", "Use a list that names each file once.")
    _diagnostic_fail("http_release.checksums", "checksums", checksums + " has no SHA-256 or SHA-512 checksum for `" + asset + "`", "Use the project's list for this version, or the checksum file next to each download with {url}. This one names: " + _names_shown(_unique([names[-1] for _, names in named])))

def _http_release_resolver(ctx):
    spec = _http_release_spec(ctx)
    tables = _release_tables(ctx, spec)
    locking = struo_lock_request(ctx)
    if locking == None:
        return _release_locked_attrs(ctx, spec, tables)
    if not locking["update"] and _http_release_mismatch(spec, tables) == None:
        return {"targets": [_release_proposal(spec, tables)]}
    for item in locking["update"]:
        asked = item.partition("@")[2]
        if asked and asked != spec["version"]:
            _diagnostic_fail("lock.update", "version", "`" + spec["name"] + "` cannot move to " + asked + ", because struo.star asks for " + spec["version"], "Change version in struo.star and run `struo lock`.")
    args = {"spec": spec, "previous": tables, "refresh": locking["refresh"]}
    proposal = spec["name"] + "_lock"
    lists = {content_sha256(file["checksums"])[:16]: file["checksums"] for file in spec["files"].values() if "checksums" in file}
    if not lists:
        return dict(_http_release_pins(args, {}), roots = ["./" + proposal])
    prefix = spec["name"] + "_checksums_"
    references = ["./" + prefix + key for key in lists]
    return {
        "targets": [{"name": prefix + key, "kind": "release_file", "attrs": {"url": url, "refresh": locking["refresh"]}} for key, url in lists.items()],
        "roots": ["./" + proposal],
        "deferred": [defer_graph(
            key = spec["name"] + "_checksums",
            after = references,
            read = {reference: ["body"] for reference in references},
            implementation = "http_release_checksums",
            promises = {proposal: "lock_proposal"},
            args = dict(args, lists = lists),
        )],
    }

def http_release_checksums(ctx):
    args = ctx["args"]
    texts = {args["lists"][reference.rsplit("_", 1)[-1]]: ctx["inputs"][reference][0]["files"]["body"] for reference in ctx["after"]}
    return _http_release_pins(args, {
        platform: _published_checksum(texts[file["checksums"]], file["checksums"], file["url"], file["asset"])
        for platform, file in args["spec"]["files"].items()
    })

# Every file is downloaded, so a published checksum is compared with the file
# itself before anything is pinned.
def _http_release_pins(args, published):
    spec = args["spec"]
    known = _unique([token for word in [spec["name"], spec["version"]] + spec["executables"] for token in _asset_tokens(word)])
    pins = {platform: dict(file, sha256 = "") for platform, file in spec["files"].items()}
    return _release_pin(spec, spec["version"], pins, previous = args["previous"], refresh = args["refresh"], known = known, published = published)

def _http_release_impl(ctx):
    spec = _http_release_spec(ctx)
    tables = json_decode(ctx["attr"].get("_pins") or "{}")
    mismatch = _http_release_mismatch(spec, tables)
    if mismatch:
        struo_lock_stale(ctx, _RELEASE_LOCK, mismatch + ".")
    return _release_provider(
        ctx,
        spec,
        tables,
        repair = "Add \"<platform>\" to urls if the project publishes a file for it, and run `struo lock`.",
        package = {"ecosystem": "http", "name": spec["name"]},
    )

http_release = target_kind(
    docs = "A tool from the download links of the project that publishes it. `struo lock` records the checksum and programs of the file for each platform; builds download exactly that file.",
    attrs = [
        attr("version", "string", required = True, docs = "Version to use. It replaces `{version}` in the addresses.", configurable = False),
        attr("urls", "map<string, string>", required = True, docs = "Address of the program or archive for each platform, of " + ", ".join(["`" + platform + "`" for platform in _RELEASE_PLATFORMS]) + ". The key `*` is for a file that runs on every platform without its own entry.", configurable = False),
        attr("checksums", "string", docs = "Address of the checksums that the project publishes, which `struo lock` compares with the files it downloads. `{version}` and `{url}`, the address of each file, are replaced.", configurable = False),
        attr("executables", "list<string>", docs = "Programs to use, without `.exe`. Defaults to the target's name.", configurable = False),
        attr("_pins", "string", docs = "Set by the resolver: what struo.lock holds for this tool.", configurable = False),
    ],
    providers = ["artifact", "struo_executable"],
    verbs = [verb("build", ["default", "artifact"])],
    examples = [example("http-release-minimal", name = "Tool from a download link", use_when = "A step needs a program that its project publishes on its own site instead of GitHub.")],
    lock = _RELEASE_LOCK,
    lock_per_target = True,
    resolver = _http_release_resolver,
    impl = _http_release_impl,
)
