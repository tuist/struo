# Pins that `struo lock` records under `struo.lock/`: one directory per
# ecosystem, below it one per project, and one file per package name. The
# ecosystem comes first so that no project can be mistaken for one.
#
# A file holds only facts about its own package, one table per pinned version,
# so changes to different packages never touch the same file.

_STRUO_LOCK_FIELDS = {"sha256": "string", "source": "string", "uses": "list"}

def struo_lock_path(ctx, ecosystem):
    package = ctx["label"]["package"]
    return "struo.lock/" + ecosystem + ("/" + package if package else "")

# The tables of every pinned package by package name, or None without pins.
def struo_lock_read(ctx, ecosystem):
    directory = struo_lock_path(ctx, ecosystem)
    absolute = workspace_root().rstrip("/") + "/" + directory
    if not host_directory_exists(absolute):
        return None
    pins = {}
    for file in sorted(host_read_dir(absolute)):
        path = directory + "/" + file

        # A nested project may live in a directory called `name.toml`.
        if not file.endswith(".toml") or not host_file_exists(absolute + "/" + file):
            continue
        text = host_file_read(absolute + "/" + file)
        if "\n<<<<<<< " in "\n" + text:
            _diagnostic_fail("lock.conflict", "lock", path + " has a merge conflict", "Keep the tables of both sides, then run `struo lock`.")
        document = toml_decode(text)
        for key, fields in document.items():
            for field, value in (fields if type(fields) == "dict" else {"": None}).items():
                if type(value) != _STRUO_LOCK_FIELDS.get(field):
                    _diagnostic_fail("lock.format", "lock", path + " holds `" + key + ("." + field if field else "") + "`, which this Struo does not understand", "Update Struo, or delete the file and run `struo lock`.")
        pins[file.removesuffix(".toml")] = document
    return pins or None

# What `struo lock` asks of this resolver, or None while building.
def struo_lock_request(ctx):
    request = (ctx.get("attrs") or ctx.get("attr") or {}).get("_lock") or {}
    return {"update": request.get("update") or [], "refresh": request["refresh"][0]} if request else None

# File contents by file name, from `(package name, table name, fields)`.
def struo_lock_files(entries):
    files = {}
    spellings = {}
    for name, table, fields in entries:
        # macOS and Windows would write both spellings to one file.
        if spellings.setdefault(name.lower(), name) != name:
            fail("struo.lock cannot pin both `" + spellings[name.lower()] + "` and `" + name + "`, whose names differ only in case")
        lines = ["[" + _json_string(table) + "]"]
        for field, value in fields.items():
            lines.append(field + " = " + ("[" + ", ".join([_json_string(item) for item in value]) + "]" if type(value) == "list" else _json_string(value)))
        files.setdefault(name + ".toml", []).append("\n".join(lines) + "\n")
    return {file: "\n".join(tables) for file, tables in files.items()}

def struo_lock_stale(ctx, ecosystem, message):
    _diagnostic_fail("lock.stale", "lock", struo_lock_path(ctx, ecosystem) + " is out of date: " + message, "Run `struo lock`.")

def _lock_proposal_impl(ctx):
    output = declare_output("lock.json")
    write_path(output, _json_encode(ctx["attr"]["files"]))
    return {"lock_proposal": output, "notes": ctx["attr"].get("notes") or []}

lock_proposal = target_kind(
    docs = "The pins a project's resolver proposes for its directory under struo.lock. `struo lock` builds it and writes the files.",
    attrs = [attr("files", "map<string, string>", required = True, docs = "File contents by file name, one file per package. Empty when the project needs no pins.", configurable = False), attr("notes", "list<string>", default = "[]", docs = "What `struo lock` tells the user about these pins, such as the lockfile they were imported from.", configurable = False)],
    providers = ["lock_proposal"],
    verbs = [verb("build", [])],
    examples = [example("cargo-struo-lock", name = "Cargo workspace pinned by struo.lock", use_when = "Pin a project's dependencies with `struo lock`.", entrypoint = "cargo_workspace")],
    impl = _lock_proposal_impl,
)
