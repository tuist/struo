_SWIFTPM_DARWIN_CAPABILITY = """
import ctypes
import json
import os
import stat
import unicodedata

foundation = ctypes.CDLL("/System/Library/Frameworks/Foundation.framework/Foundation")
objc = ctypes.CDLL("/usr/lib/libobjc.A.dylib")
libc = ctypes.CDLL(None, use_errno=True)
foundation.NSHomeDirectory
objc.objc_getClass
objc.sel_registerName
objc.objc_msgSend
libc.realpath
libc.free
print("struo-darwin-observer-v1")
"""

_SWIFTPM_DARWIN_OBSERVATION = """
import ctypes
import json
import os
import stat
import unicodedata

request = json.loads(os.environ["STRUO_SWIFT_NATIVE_OBSERVATION_REQUEST"])
captured_bytes = 0

def admit(text):
    global captured_bytes
    captured_bytes += len(text.encode("utf-8"))
    if captured_bytes > 262144:
        raise ValueError("native configuration capture exceeds 256 KiB")

def attributes(path):
    try:
        return os.lstat(path)
    except FileNotFoundError:
        return None

def valid_path(path):
    if not path.startswith("/") or "\\0" in path or (path != "/" and any(part in ("", ".", "..") for part in path[1:].split("/"))):
        raise ValueError("invalid native configuration path")

def inspect(path):
    valid_path(path)
    if path == "/":
        raise ValueError("native configuration cannot inspect the filesystem root")
    current = ""
    for component in path[1:].split("/"):
        current += "/" + component
        info = attributes(current)
        if info is None:
            return None
        if stat.S_ISLNK(info.st_mode):
            raise ValueError("native configuration aliases are unsupported: " + current)
    return attributes(path)

result = {}
plan = request
roots = {}
anchors = []

if request["operation"] == "registry":
    foundation = ctypes.CDLL("/System/Library/Frameworks/Foundation.framework/Foundation")
    objc = ctypes.CDLL("/usr/lib/libobjc.A.dylib")
    objc.objc_getClass.argtypes = [ctypes.c_char_p]
    objc.objc_getClass.restype = ctypes.c_void_p
    objc.sel_registerName.argtypes = [ctypes.c_char_p]
    objc.sel_registerName.restype = ctypes.c_void_p
    foundation.NSHomeDirectory.restype = ctypes.c_void_p
    libc = ctypes.CDLL(None, use_errno=True)
    libc.realpath.argtypes = [ctypes.c_char_p, ctypes.c_void_p]
    libc.realpath.restype = ctypes.c_void_p
    libc.free.argtypes = [ctypes.c_void_p]

    def send(receiver, selector, *args):
        signature = ctypes.CFUNCTYPE(ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p, *([ctypes.c_void_p] * len(args)))
        return signature(("objc_msgSend", objc))(receiver, objc.sel_registerName(selector.encode("ascii")), *args)

    def text(string):
        pointer = send(string, "UTF8String")
        if not pointer:
            raise ValueError("native location is not UTF-8")
        return ctypes.string_at(pointer).decode("utf-8")

    def native_anchor(raw):
        valid_path(raw)
        existing = raw
        suffix = ""
        missing = []
        while attributes(existing) is None:
            missing.append(existing)
            existing, name = os.path.split(existing)
            suffix = "/" + name + suffix
        pointer = libc.realpath(existing.encode("utf-8"), None)
        if not pointer:
            raise OSError(ctypes.get_errno(), "resolving native location")
        try:
            resolved = ctypes.string_at(pointer).decode("utf-8")
        finally:
            libc.free(pointer)
        anchors.append({"path": existing, "resolved": resolved, "missing": missing})
        return (resolved.rstrip("/") + suffix) if suffix else resolved

    manager = send(objc.objc_getClass(b"NSFileManager"), "defaultManager")

    def directory(kind):
        url = send(send(manager, "URLsForDirectory:inDomains:", kind, 1), "firstObject")
        return native_anchor(text(send(url, "path"))) if url else None

    home = native_anchor(text(foundation.NSHomeDirectory()))
    library = directory(5)
    cache = directory(13)
    roots["\\0home"] = home.rstrip("/")
    if library is not None:
        roots["\\0library"] = library.rstrip("/")
    plan = request["fallback" if library is None else "library"]
    locations = {"schema": 1, "home": home, "library": library, "cache": cache}
    if library is None and "XDG_CONFIG_HOME" in os.environ:
        xdg = native_anchor(os.environ["XDG_CONFIG_HOME"])
        roots["\\0xdg"] = xdg.rstrip("/")
        locations["xdg_config_home"] = xdg
    result.update(locations=locations, anchor_observations=anchors)

def paths(kind):
    common = request.get("common_files", []) if "files" in plan and kind == "files" else []
    expanded = []
    for path in plan[kind] + common:
        if path.startswith("\\0"):
            root, suffix = path.split("/", 1)
            path = roots[root] + "/" + suffix
        expanded.append(path)
    return sorted(set(expanded), key=lambda path: path.encode("utf-8"))

files = {}
directories = {}
for path in paths("files"):
    admit(path)
    info = inspect(path)
    if info is None:
        files[path] = None
        continue
    if not stat.S_ISREG(info.st_mode):
        raise ValueError("native configuration must be a regular file")
    with open(path, "rb") as source:
        data = source.read(65537)
    if len(data) > 65536:
        raise ValueError("native configuration file exceeds 64 KiB")
    contents = data.decode("utf-8")
    admit(contents)
    files[path] = {"contents": contents, "mode": stat.S_IMODE(info.st_mode)}
for path in paths("directories"):
    admit(path)
    info = inspect(path)
    if info is None:
        directories[path] = None
        continue
    if not stat.S_ISDIR(info.st_mode):
        raise ValueError("native configuration must be a directory")
    entries = []
    with os.scandir(path) as iterator:
        for child in iterator:
            if len(entries) >= 4096:
                raise ValueError("native configuration directory exceeds 4096 entries")
            admit(child.name)
            mode = child.stat(follow_symlinks=False).st_mode
            kind = next((name for check, name in [(stat.S_ISREG, "Regular"), (stat.S_ISDIR, "Directory"), (stat.S_ISLNK, "SymbolicLink"), (stat.S_ISSOCK, "Socket"), (stat.S_ISBLK, "BlockSpecial"), (stat.S_ISCHR, "CharacterSpecial")] if check(mode)), "Unknown")
            entries.append({"name": child.name, "kind": "NSFileType" + kind})
    directories[path] = {"entries": sorted(entries, key=lambda entry: unicodedata.normalize("NFC", entry["name"])), "mode": stat.S_IMODE(info.st_mode)}
result.update(files=files, directories=directories)
print(json.dumps(result, sort_keys=True))
"""
