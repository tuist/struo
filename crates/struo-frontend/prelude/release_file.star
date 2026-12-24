# What tools have in common whose projects publish one file per platform:
# reading a file's name, finding the programs in an archive, pinning both with
# `struo lock`, and downloading exactly the pinned file in a build.

_RELEASE_LOCK = "tools"
_RELEASE_PLATFORMS = ["linux-arm64", "linux-x86_64", "macos-arm64", "macos-x86_64", "windows-arm64", "windows-x86_64"]
_RELEASE_NAMES_SHOWN = 12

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

def _names_shown(names):
    shown = ", ".join(names[:_RELEASE_NAMES_SHOWN])
    return shown + (" and " + str(len(names) - _RELEASE_NAMES_SHOWN) + " more" if len(names) > _RELEASE_NAMES_SHOWN else "") if names else "none"

# What Windows can run, in order of preference. An archive for every system often
# has a shell script next to these.
_WINDOWS_PROGRAMS = [".exe", ".cmd", ".bat"]

def _program_rank(path):
    return ([path.lower().endswith(ending) for ending in _WINDOWS_PROGRAMS] + [True]).index(True)

def _tool_file_name(path, os):
    name = path.rsplit("/", 1)[-1]
    if os == "windows":
        for ending in _WINDOWS_PROGRAMS:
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
        ranked = sorted([(path.count("/"), _program_rank(path), path) for path in exact or loose])
        if not ranked:
            return {"missing": name, "paths": paths}
        found.append(ranked[0][-1])
    return {"strip_components": strip, "executables": found}

# The file ending that says how to unpack a file, or None for a program.
def _release_format(name):
    for ending, format in _ASSET_FORMATS:
        if name.lower().endswith(ending):
            return format
    return None

# The targets that turn the file chosen for each platform into pins. A file
# without a checksum is downloaded to compute it, and an archive to find the
# programs in it. `published` holds checksums to compare it with, by platform.
def _release_pin(spec, tag, pins, previous, refresh, missing = [], authorization = "", known = [], published = {}):
    inspected = {}
    targets = {}
    for platform, pin in pins.items():
        format = _release_format(pin["asset"])
        if format == None:
            if len(spec["executables"]) != 1:
                _diagnostic_fail(spec["kind"] + ".executables", "executables", "`" + pin["asset"] + "` is one program, not an archive with " + ", ".join(spec["executables"]), "List one name in executables.")
            endings = [ending for ending in _WINDOWS_PROGRAMS if pin["asset"].lower().endswith(ending)]
            pin["executables"] = [spec["executables"][0] + ((endings or [".exe"])[0] if platform.startswith("windows-") else "")]
        if format != None or not pin["sha256"]:
            name = spec["name"] + "_file_" + content_sha256(pin["url"])[:16]
            targets[name] = {
                "name": name,
                "kind": "release_file",
                "attrs": {
                    "url": pin["url"],
                    "sha256": pin["sha256"],
                    "integrity": published.get(platform) or {},
                    "format": format or "",
                    "refresh": refresh,
                    "authorization": authorization,
                },
            }
            inspected[platform] = name
    args = {"spec": spec, "previous": previous, "tag": tag, "pins": pins, "inspected": inspected, "known": known, "missing": missing, "unusable": {}, "pending": sorted(targets)}
    if not targets:
        return {"targets": [_release_locked(args)], "deferred": []}
    return dict(_release_next(args), targets = [targets[name] for name in sorted(targets)])

# The pinned versions of the tool, each with its file for every platform.
def _release_tables(ctx, spec):
    return (struo_lock_read(ctx, _RELEASE_LOCK, spec["name"]) or {}).get(spec["name"]) or {}

# What a tool's resolver returns while building.
def _release_locked_attrs(ctx, spec, tables):
    depth = len([part for part in ctx["label"]["package"].split("/") if part])
    return {
        "targets": [],
        "attrs": {"_pins": _json_encode(tables)},
        "owner_srcs": ["../" * depth + struo_lock_path(ctx, _RELEASE_LOCK) + "/" + spec["name"] + ".toml"] if tables else [],
    }

# Why pins cannot belong to the declaration, wherever its files come from.
def _release_mismatch(spec, tables):
    if not tables:
        return "it has no version of `" + spec["name"] + "`"
    if len(tables) != 1:
        return "it pins several versions of `" + spec["name"] + "`"
    for platform, facts in (tables.values()[0].get("platforms") or {}).items():
        if any([field not in facts for field in ["asset", "url", "sha256", "executables"]]) or platform not in _RELEASE_PLATFORMS:
            return "its entry for " + platform + " is incomplete"
        names = [_tool_file_name(path, platform.split("-")[0]) for path in facts["executables"]]
        if len(names) != len(spec["executables"]) or not all([name.startswith(wanted) for name, wanted in zip(names, spec["executables"])]):
            return "the executables of `" + spec["name"] + "` changed"
    return None

def _release_proposal(spec, tables, notes = []):
    return {"name": spec["name"] + "_lock", "kind": "lock_proposal", "attrs": {"files": struo_lock_files([(spec["name"], tag, fields) for tag, fields in tables.items()]), "notes": notes}}

# Reads one archive at a time, because a toolchain can hold so many files that
# the listings for all platforms together pass the limit of one evaluation.
def _release_next(args):
    reference = "./" + args["pending"][0]
    return {
        "targets": [],
        "deferred": [defer_graph(
            key = args["spec"]["name"] + "_inspect_" + str(len(args["pending"])),
            after = [reference],
            read = {reference: ["response.json"]},
            implementation = "release_inspect",
            promises = {args["spec"]["name"] + "_lock": "lock_proposal"},
            args = args,
        )],
    }

def release_inspect(ctx):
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
        return _release_next(dict(args, pending = args["pending"][1:]))
    wanted = [platform for platform in unusable if platform in spec["platforms"]]
    if wanted or (unusable and len(unusable) == len(args["pins"])):
        asset, layout = unusable[sorted(wanted or unusable)[0]]
        _diagnostic_fail(spec["kind"] + ".executables", "executables", "`" + asset + "` holds no program called `" + layout["missing"] + "`", "Set executables to the programs you need. The archive holds: " + _names_shown(layout["paths"]))
    pins = {platform: pin for platform, pin in args["pins"].items() if platform not in unusable}
    return {"targets": [_release_locked(dict(args, pins = pins, missing = sorted(args["missing"] + unusable.keys())))], "deferred": []}

def _release_locked(args):
    spec = args["spec"]
    tag = args["tag"]
    before = (args["previous"].get(tag) or {}).get("platforms") or {}
    for platform, pin in args["pins"].items():
        old = before.get(platform) or {}
        same = old.get("asset") == pin["asset"] and args["previous"][tag].get("source") == spec["source"] if spec["source"] else old.get("url") == pin["url"]
        if same and old.get("sha256") != pin["sha256"]:
            _diagnostic_fail("lock.checksum", "lock", "`" + pin["asset"] + "` of " + spec["title"] + " " + tag + " no longer has the pinned checksum", "Someone replaced a published file. Find out why before you delete the pin and run `struo lock`.")
    notes = [spec["title"] + " " + tag + " has no build for " + ", ".join(args["missing"]) + "."] if args["missing"] else []
    return _release_proposal(spec, {tag: dict({"source": spec["source"]} if spec["source"] else {}, platforms = args["pins"])}, notes)

_RELEASE_FILE = {"accept": "application/octet-stream", "user-agent": "struo"}

def _release_authorization(authorization):
    return {"authorization_env": authorization} if authorization else {}

def _release_file_impl(ctx):
    attrs = ctx["attr"]
    authorization = attrs.get("authorization") or ""
    format = attrs.get("format") or None
    if attrs.get("sha256"):
        download(urls = [attrs["url"]], integrity = {"sha256": attrs["sha256"]}, extract = format, destination = declare_output("files"), request_headers = _RELEASE_FILE, **_release_authorization(authorization))
        return {}
    response = declare_output("response")
    fetch_response(
        url = attrs["url"],
        destination = response,
        trust_identity = "release-file.v1:" + (authorization or "anonymous"),
        refresh_identity = attrs["refresh"],
        max_bytes = 4 * 1024 * 1024 * 1024,
        integrity = attrs.get("integrity") or None,
        record_sha256 = True,
        request_headers = _RELEASE_FILE,
        follow_redirects = True,
        **_release_authorization(authorization)
    )
    if format:
        extract_archive(source = response + "/body", destination = declare_output("files"), format = format)
    return {}

release_file = target_kind(
    docs = "One file of a release, unpacked so `struo lock` can record its checksum and programs. Builds never generate it.",
    attrs = [
        attr("url", "string", required = True, docs = "Address of the file.", configurable = False),
        attr("sha256", "string", docs = "Checksum the project publishes for the file. Without one, `struo lock` computes it.", configurable = False),
        attr("integrity", "map<string, string>", default = "{}", docs = "Published checksum to compare the file with while `struo lock` computes its own, by algorithm.", configurable = False),
        attr("format", "string", docs = "Archive format, or empty for a program.", configurable = False),
        attr("refresh", "string", required = True, docs = "Identity of this observation.", configurable = False),
        attr("authorization", "string", docs = "Authorization scheme and the environment variable that holds the token.", configurable = False),
    ],
    providers = ["release_file"],
    verbs = [verb("build", [])],
    examples = [example("github-release-lookup", name = "What `struo lock` reads from GitHub", use_when = "See what `struo lock` unpacks to pin a tool.")],
    impl = _release_file_impl,
)

# Downloads the pinned file for the machine that runs the commands.
def _release_provider(ctx, spec, tables, repair, package, authorization = ""):
    tag = tables.keys()[0]
    platforms = tables[tag]["platforms"]
    machine = execution_platform()
    if machine == None:
        _diagnostic_fail(spec["kind"] + ".unknown_platform", None, "Struo does not know which platform the selected provider runs commands on, so it cannot choose a file of `" + spec["name"] + "`", "Declare it in struo.star: use_infrastructure(execution = {..., \"properties\": {\"platform\": {\"OSFamily\": \"linux\", \"Arch\": \"x86_64\"}}}).")
    platform = machine["os"] + "-" + machine["arch"]
    pin = platforms.get(platform)
    if pin == None:
        _diagnostic_fail(spec["kind"] + ".no_asset", None, spec["title"] + " " + tag + " has no file for " + platform + "; struo.lock pins " + ", ".join(sorted(platforms)), repair.replace("<platform>", platform))
    root = declare_output("root")
    download(
        urls = [pin["url"]],
        integrity = {"sha256": pin["sha256"]},
        extract = _release_format(pin["asset"]),
        strip_components = pin.get("strip_components", 0),
        executables = pin["executables"],
        destination = root,
        request_headers = _RELEASE_FILE,
        display_name = "Fetch " + spec["name"] + " " + tag,
        presentation = _action_metadata(package = _action_package(version = tag, digest = "sha256:" + pin["sha256"], **package), platforms = [_action_platform("struo", platform, usage = "execution")]),
        **_release_authorization(authorization)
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
