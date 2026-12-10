_SWIFTPM_NATIVE_OBSERVATION = """
import Foundation

do {
let request = try JSONSerialization.jsonObject(with: Data(ProcessInfo.processInfo.environment["STRUO_SWIFT_NATIVE_OBSERVATION_REQUEST"]!.utf8)) as! [String: Any]
let manager = FileManager.default
var capturedBytes = 0
func admit(_ text: String) throws {
    capturedBytes += text.utf8.count
    guard capturedBytes <= 262144 else { throw CocoaError(.fileReadTooLarge) }
}
func attributes(_ path: String) throws -> [FileAttributeKey: Any]? {
    do { return try manager.attributesOfItem(atPath: path) }
    catch let error as NSError {
        if error.domain == NSCocoaErrorDomain && [NSFileNoSuchFileError, NSFileReadNoSuchFileError].contains(error.code) { return nil }
        throw error
    }
}
func inspect(_ path: String) throws -> [FileAttributeKey: Any]? {
    guard path.hasPrefix("/"), !path.unicodeScalars.contains(where: { $0.value == 0 }) else { throw CocoaError(.fileReadInvalidFileName) }
    let components = path.split(separator: "/", omittingEmptySubsequences: false).dropFirst()
    guard components.allSatisfy({ !$0.isEmpty && $0 != "." && $0 != ".." }) else { throw CocoaError(.fileReadInvalidFileName) }
    var current = ""
    for component in components {
        current += "/" + component
        guard let info = try attributes(current) else { return nil }
        guard info[.type] as? FileAttributeType != .typeSymbolicLink else {
            throw NSError(domain: "StruoNativeConfiguration", code: 1, userInfo: [NSLocalizedDescriptionKey: "native configuration aliases are unsupported: " + current])
        }
    }
    return try attributes(path)
}
var result: [String: Any] = [:]
var plan = request
var roots: [String: String] = [:]
var anchors: [[String: Any]] = []
func nativeAnchor(_ raw: String) throws -> String {
    guard raw.hasPrefix("/"), !raw.unicodeScalars.contains(where: { $0.value == 0 }), raw == "/" || raw.dropFirst().split(separator: "/", omittingEmptySubsequences: false).allSatisfy({ !$0.isEmpty && $0 != "." && $0 != ".." }) else { throw CocoaError(.fileReadInvalidFileName) }
    var existing = raw
    var suffix = ""
    var missing: [String] = []
    while try attributes(existing) == nil {
        missing.append(existing)
        let separator = existing.lastIndex(of: "/")!
        suffix = String(existing[separator...]) + suffix
        existing = separator == existing.startIndex ? "/" : String(existing[..<separator])
    }
    guard let canonical = realpath(existing, nil) else { throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno)) }
    defer { free(canonical) }
    guard let resolved = String(validatingCString: canonical) else { throw CocoaError(.fileReadInapplicableStringEncoding) }
    anchors.append(["path": existing, "resolved": resolved, "missing": missing])
    return suffix.isEmpty ? resolved : (resolved == "/" ? "" : resolved) + suffix
}
if request["operation"] as? String == "registry" {
    let home = try nativeAnchor(NSHomeDirectory())
    let library = try manager.urls(for: .libraryDirectory, in: .userDomainMask).first.map { try nativeAnchor($0.path) }
    let cache = try manager.urls(for: .cachesDirectory, in: .userDomainMask).first.map { try nativeAnchor($0.path) }
    roots["\\0home"] = home == "/" ? "" : home
    if let library { roots["\\0library"] = library == "/" ? "" : library }
    plan = request[library == nil ? "fallback" : "library"] as! [String: Any]
    var locations: [String: Any] = ["schema": 1, "home": home, "library": library.map { $0 as Any } ?? NSNull(), "cache": cache.map { $0 as Any } ?? NSNull()]
    if library == nil, let raw = ProcessInfo.processInfo.environment["XDG_CONFIG_HOME"] {
        let xdg = try nativeAnchor(raw)
        roots["\\0xdg"] = xdg == "/" ? "" : xdg
        locations["xdg_config_home"] = xdg
    }
    result["locations"] = locations
    result["anchor_observations"] = anchors
}
func paths(_ kind: String) throws -> [String] {
    let common = plan["files"] != nil && kind == "files" ? request["common_files"] as? [String] ?? [] : []
    let expanded = try ((plan[kind] as! [String]) + common).map { path in
        guard path.hasPrefix("\\0") else { return path }
        guard let separator = path.firstIndex(of: "/"), let root = roots[String(path[..<separator])] else { throw CocoaError(.fileReadInvalidFileName) }
        return root + path[separator...]
    }
    var seen = Set<[UInt8]>()
    return expanded.filter { seen.insert(Array($0.utf8)).inserted }.sorted { $0.utf8.lexicographicallyPrecedes($1.utf8) }
}
do {
    var files: [String: Any] = [:]
    var directories: [String: Any] = [:]
    for path in try paths("files") {
        try admit(path)
        guard let info = try inspect(path) else { files[path] = NSNull(); continue }
        guard info[.type] as? FileAttributeType == .typeRegular else { throw CocoaError(.fileReadUnsupportedScheme) }
        let file = try FileHandle(forReadingFrom: URL(fileURLWithPath: path))
        defer { try? file.close() }
        var data = Data()
        while data.count <= 65536 {
            let chunk = try file.read(upToCount: min(8192, 65537 - data.count)) ?? Data()
            if chunk.isEmpty { break }
            data.append(chunk)
        }
        guard data.count <= 65536, let text = String(data: data, encoding: .utf8) else { throw CocoaError(.fileReadInapplicableStringEncoding) }
        try admit(text)
        files[path] = ["contents": text, "mode": info[.posixPermissions] as! NSNumber]
    }
    for path in try paths("directories") {
        try admit(path)
        guard let info = try inspect(path) else { directories[path] = NSNull(); continue }
        guard info[.type] as? FileAttributeType == .typeDirectory else { throw CocoaError(.fileReadUnsupportedScheme) }
        var enumerationError: Error?
        guard let iterator = manager.enumerator(at: URL(fileURLWithPath: path), includingPropertiesForKeys: [], options: [.skipsSubdirectoryDescendants], errorHandler: { _, error in enumerationError = error; return false }) else { throw CocoaError(.fileReadUnknown) }
        var names: [String] = []
        for case let child as URL in iterator {
            guard names.count < 4096 else { throw CocoaError(.fileReadTooLarge) }
            try admit(child.lastPathComponent)
            names.append(child.lastPathComponent)
        }
        if let enumerationError { throw enumerationError }
        names.sort()
        var entries: [[String: String]] = []
        for name in names {
            guard let child = try attributes(path + "/" + name), let kind = child[.type] as? FileAttributeType else { throw CocoaError(.fileReadUnknown) }
            entries.append(["name": name, "kind": kind.rawValue])
        }
        directories[path] = ["entries": entries, "mode": info[.posixPermissions] as! NSNumber]
    }
    result["files"] = files
    result["directories"] = directories
}
let encoded = try JSONSerialization.data(withJSONObject: result, options: [.sortedKeys])
FileHandle.standardOutput.write(encoded)
} catch {
    FileHandle.standardError.write(Data(("Swift native configuration capture failed: " + error.localizedDescription + "\\n").utf8))
    exit(1)
}
"""

def _swiftpm_native_observation(swift, environment, request):
    python = ""
    xcrun = host_which_optional("xcrun") if host_os() == "macos" else ""
    if _apple_is_toolchain_text(swift):
        # The selected Swift exists only where actions run. The observation
        # reads this host's user configuration, so the host's own observer
        # answers it, without the placeholder-bearing toolchain variables.
        environment = {name: value for name, value in environment.items() if not _apple_is_toolchain_text(value)}
        if host_os() != "macos":
            return _swiftpm_host_observation(environment, request)
        python = "/usr/bin/python3" if host_path_exists("/usr/bin/python3") else ""
        swift = host_which_optional("swift")
    elif xcrun:
        native_swift = host_command([xcrun, "--find", "swift"], env = environment, check = False, max_output_bytes = 4096).strip()
        if swift == native_swift:
            python = host_which_optional("python3")
            if python == "/usr/bin/python3":
                python = host_command([xcrun, "--find", "python3"], env = environment, check = False, max_output_bytes = 4096).strip()
                python = host_which_optional(python) if python else ""
    if python and host_command(
        [python, "-I", "-S", "-c", _SWIFTPM_DARWIN_CAPABILITY],
        env = environment, check = False, read_only_workspace = True, max_output_bytes = 4096,
        cwd = private_path("native-observation"),
    ).strip() != "struo-darwin-observer-v1":
        python = ""
    if not python and not swift:
        fail("Swift native configuration capture on macOS needs `/usr/bin/python3` or a host `swift` when the toolchain comes from committed facts")
    argv = [python, "-I", "-S", "-c", _SWIFTPM_DARWIN_OBSERVATION] if python else [swift, "-module-cache-path", private_path("module-cache"), "-e", _SWIFTPM_NATIVE_OBSERVATION]
    result = json_decode(host_command(
        argv,
        env = dict(environment, STRUO_SWIFT_NATIVE_OBSERVATION_REQUEST = _json_encode(request)), read_only_workspace = True, max_output_bytes = 2 * 1024 * 1024,
        cwd = private_path("native-observation"),
    ))
    for anchor in result.get("anchor_observations") or []:
        if host_path_canonicalize(anchor["path"]) != anchor["resolved"]:
            fail("Swift native location changed during configuration capture")
        for path in anchor["missing"]:
            if host_path_exists(path):
                fail("Swift native location appeared during configuration capture")
    return result

# The native observation answered with Struo's own host reads, for a host
# that is not macOS and has no Swift: the toolchain comes from committed facts,
# and SwiftPM there keeps its configuration under `~/.swiftpm` or
# `XDG_CONFIG_HOME`, with no `Library` directory. It returns the same shape,
# limits and alias rejection as the Swift and Python observers.
def _swiftpm_host_observation(environment, request):
    budget = {"bytes": 0}
    def admit(text):
        budget["bytes"] += len(text)
        if budget["bytes"] > 262144:
            fail("Swift native configuration capture failed: native configuration capture exceeds 256 KiB")
    def valid(path):
        if not path.startswith("/") or "\x00" in path or (path != "/" and any([part in ["", ".", ".."] for part in path[1:].split("/")])):
            fail("Swift native configuration capture failed: invalid native configuration path")
    def inspect(path):
        valid(path)
        if path == "/":
            fail("Swift native configuration capture failed: native configuration cannot inspect the filesystem root")
        current = ""
        for component in path[1:].split("/"):
            current += "/" + component
            if not host_path_exists(current):
                return False
            if host_symlink_target(current):
                fail("Swift native configuration capture failed: native configuration aliases are unsupported: " + current)
        return True
    anchors = []
    def anchor(raw):
        valid(raw)
        existing = raw.rstrip("/") or "/"
        suffix = ""
        missing = []
        for _ in range(len(raw.split("/"))):
            if existing == "/" or host_path_exists(existing):
                break
            missing.append(existing)
            parent, _, name = existing.rpartition("/")
            suffix = "/" + name + suffix
            existing = parent or "/"
        resolved = host_path_canonicalize(existing)
        anchors.append({"path": existing, "resolved": resolved, "missing": missing})
        return (resolved.rstrip("/") + suffix) if suffix else resolved
    result = {}
    plan = request
    roots = {}
    if request["operation"] == "registry":
        home = anchor(environment["HOME"])
        roots["\x00home"] = home.rstrip("/")
        plan = request["fallback"]
        locations = {"schema": 1, "home": home, "library": None, "cache": None}
        if "XDG_CONFIG_HOME" in environment:
            xdg = anchor(environment["XDG_CONFIG_HOME"])
            roots["\x00xdg"] = xdg.rstrip("/")
            locations["xdg_config_home"] = xdg
        result["locations"] = locations
        result["anchor_observations"] = anchors
    def paths(kind):
        common = request.get("common_files") or [] if "files" in plan and kind == "files" else []
        expanded = []
        for path in plan[kind] + common:
            if path.startswith("\x00"):
                root, _, rest = path.partition("/")
                if root not in roots:
                    fail("Swift native configuration capture failed: unknown native location root")
                path = roots[root] + "/" + rest
            expanded.append(path)
        return sorted(_unique(expanded))
    files = {}
    for path in paths("files"):
        admit(path)
        if not inspect(path):
            files[path] = None
            continue
        if not host_file_exists(path, no_follow = True):
            fail("Swift native configuration capture failed: native configuration must be a regular file: " + path)
        if host_file_size(path) > 65536:
            fail("Swift native configuration capture failed: native configuration file exceeds 64 KiB: " + path)
        contents = host_file_read(path, capture_errors = True)
        if contents["value"] == None:
            fail("Swift native configuration capture failed: native configuration is not UTF-8: " + path)
        admit(contents["value"])
        files[path] = {"contents": contents["value"], "mode": host_file_mode(path)}
    directories = {}
    for path in paths("directories"):
        admit(path)
        if not inspect(path):
            directories[path] = None
            continue
        if not host_directory_exists(path, no_follow = True):
            fail("Swift native configuration capture failed: native configuration must be a directory: " + path)
        names = host_read_dir(path)
        if len(names) > 4096:
            fail("Swift native configuration capture failed: native configuration directory exceeds 4096 entries")
        entries = []
        for name in names:
            admit(name)
            child = path + "/" + name
            if host_symlink_target(child):
                kind = "SymbolicLink"
            elif host_directory_exists(child, no_follow = True):
                kind = "Directory"
            elif host_file_exists(child, no_follow = True):
                kind = "Regular"
            else:
                kind = "Unknown"
            entries.append({"name": name, "kind": "NSFileType" + kind})
        directories[path] = {"entries": sorted(entries, key = lambda entry: unicode_normalize(entry["name"])), "mode": host_path_mode(path)}
    result["files"] = files
    result["directories"] = directories
    return result

def _swiftpm_native_context(swift, environment):
    environment = dict(environment)
    if any([environment.get(name) for name in ["SWIFTPM_SOURCE_CONTROL_TOKEN", "SWIFTPM_NETRC_DATA", "SWIFTPM_REGISTRY_TOKEN", "SWIFTPM_REGISTRY_LOGIN", "SWIFTPM_REGISTRY_PASSWORD"]]):
        fail("Swift native evaluation cannot consume ambient credentials or keychain authority")
    guards = []
    for name in ["HOME", "XDG_CONFIG_HOME", "CFFIXED_USER_HOME", "SWIFTPM_MIRROR_CONFIG"]:
        if name in environment:
            continue
        snapshot = host_env_snapshot(name, include_value = True)
        guards.append({"kind": "environment", "name": name, "expected": snapshot["state"]})
        if snapshot["state"]["kind"] != "absent":
            if snapshot["value"] == None:
                fail("Swift native evaluation requires UTF-8 environment variable `" + name + "`")
            environment[name] = snapshot["value"]
    if "HOME" not in environment:
        fail("Swift native evaluation requires an explicit HOME to share the probe environment; native locations are not inferred from it")
    return {"swift": swift, "environment": environment, "guards": guards}

def _swiftpm_validate_locations(locations):
    if locations.get("schema") != 1:
        fail("unsupported Swift native location probe schema")
    for key in ["home", "library", "cache"]:
        path = locations.get(key)
        if path == None and key != "home":
            continue
        if type(path) != "string" or not path.startswith("/") or (path != "/" and any([part in ["", ".", ".."] for part in path[1:].split("/")])):
            fail("invalid Swift native location `" + key + "`")

def _swiftpm_capture_configuration(context, files = [], directories = []):
    if not files and not directories:
        return {"files": {}, "directories": {}, "guards": []}
    result = _swiftpm_native_observation(context["swift"], context["environment"], {"operation": "inspect", "files": sorted(_unique(files)), "directories": sorted(_unique(directories))})
    return _swiftpm_guard_configuration(result, files, directories)

def _swiftpm_guard_configuration(result, files, directories):
    guards = []
    for kind, paths in [("files", files), ("directories", directories)]:
        for path in sorted(_unique(paths)):
            if path not in result[kind]:
                fail("Swift native configuration observation omitted a requested path")
            captured = result[kind][path]
            if captured == None:
                guards.append({"kind": "file", "root": "/", "read": {"path": path[1:], "expected": {"kind": "absent"}}})
            elif kind == "files":
                guards.append({"kind": "file", "root": "/", "read": {"path": path[1:], "expected": {"kind": "sha256", "digest": content_digest(captured["contents"], "sha256")}, "mode": captured["mode"]}})
            else:
                guards.append({"kind": "directory", "root": "/", "directory": {"path": path[1:], "entries": [entry["name"] for entry in captured["entries"]], "exclude": [], "mode": captured["mode"]}})
    return dict(result, guards = guards)
