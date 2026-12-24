def _apple_module_helper(swiftc, argv, sources, products, compatibility):
    if _apple_is_toolchain_text(swiftc["swiftc_path"]):
        return
    for i, arg in enumerate(argv):
        if arg == "-enable-upcoming-feature" or (arg == "-enable-experimental-feature" and argv[i + 1] != "DebugDescriptionMacro"):
            return
    if [p for p in argv if p.endswith(".swift")] != sources:
        return
    compiler = swiftc["swiftc_path"]
    swift = _parent_dir(compiler) + "/swift"
    host = _parent_dir(_parent_dir(compiler)) + "/lib/swift/host"
    if not host_file_exists(swift) or not host_file_exists(host + "/libSwiftParser.dylib"):
        return
    flags = ["-sdk", swiftc["sdk_path"], "-I", host, "-L", host]
    # Probe the actual script: Xcode ships several incompatible SwiftSyntax APIs.
    probe = host_cached_command(
        [swift] + flags + ["{{struo.command_files}}/Reuse.swift"],
        inputs = [], identity = swiftc["identity"], env = swiftc["env"],
        files = {"Reuse.swift": _APPLE_MODULE_REUSE}, check = False,
    )
    if probe.strip() != "ready":
        return
    script = declare_output("Objects/Reuse.swift")
    helper = declare_output("Objects/Reuse")
    write_path(script, _APPLE_MODULE_REUSE)
    run_action(
        identifier = "apple_compile_module_helper",
        display_name = "Compile Swift module reuse helper",
        argv = [compiler] + flags + ["-Xlinker", "-rpath", "-Xlinker", host, script, "-o", helper],
        inputs = [script],
        outputs = [helper],
        env = swiftc["env"],
        toolchain_identity = _apple_module_toolchain_identity(swiftc) + "\x00" + host_arch(),
        resources = {"memory_bytes": 512 * 1024 * 1024},
        depends_on_prior_actions = False,
    )
    return (helper, sources, products, compatibility)

def _apple_reuse_framework_module(ctx, action, helper, sources, files, compatibility):
    argv = action["argv"]
    dependencies = [p for p in action["inputs"] if p not in sources]
    # The object action's compatibility already includes the compiler and SDK.
    state = local_execution_state(
        namespace = "swift.module.v1",
        key = [ctx["label"]["id"], action["identifier"]],
        compatibility = content_sha256(_json_encode([compatibility, argv, action["env"], files, dependencies, content_sha256(_APPLE_MODULE_REUSE)])),
        compatibility_inputs = dependencies,
        estimated_growth_bytes = 64 * 1024 * 1024,
    )
    action["inputs"] = action["inputs"] + [helper]
    action["local_state"] = state
    action["argv"] = [helper, state["path"], str(len(files))] + files + argv

_APPLE_MODULE_REUSE = r'''import Foundation
import CryptoKit
import SwiftParser
import SwiftSyntax

func digest(_ data: Data) -> Data { Data(SHA256.hash(data: data)) }

// Match the separate frontend's skip-non-inlinable-bodies-without-types policy.
// Inspect nested scopes too: even a type inside a closure can enter the module.
func skippedBody(_ fn: FunctionDeclSyntax) -> Range<Int>? {
    let ordinary = ["open", "public", "internal", "private", "fileprivate", "static", "final", "mutating", "nonmutating", "override"]
    guard fn.attributes.isEmpty, fn.modifiers.allSatisfy({ ordinary.contains($0.name.text) }),
          fn.genericParameterClause == nil, fn.genericWhereClause == nil,
          !fn.signature.tokens(viewMode: .sourceAccurate).contains(where: { $0.text == "some" }),
          let body = fn.body else { return nil }
    let excluded: Set<String> = ["struct", "class", "enum", "actor", "protocol", "extension", "typealias",
                                 "func", "some", "macro", "#if"]
    guard !body.tokens(viewMode: .sourceAccurate).contains(where: {
        if case .stringSegment = $0.tokenKind { return false }
        return excluded.contains($0.text)
    }) else { return nil }
    return body.leftBrace.endPositionBeforeTrailingTrivia.utf8Offset..<body.rightBrace.positionAfterSkippingLeadingTrivia.utf8Offset
}

func fingerprint(_ bytes: Data) -> Data {
    guard let text = String(data: bytes, encoding: .utf8), text.utf8.elementsEqual(bytes) else { return digest(bytes) }
    let tree = Parser.parse(source: text)
    // A different line count can change a later macro expansion.
    guard !tree.hasError, !tree.tokens(viewMode: .sourceAccurate).contains(where: {
        $0.tokenKind == .atSign || $0.tokenKind == .pound || $0.tokenKind == .poundSourceLocation
    }) else { return digest(bytes) }
    var hash = SHA256()
    var offset = 0
    for item in tree.statements {
        let functions: [FunctionDeclSyntax]
        if let fn = item.item.as(FunctionDeclSyntax.self) {
            functions = [fn]
        } else if let owner = item.item.asProtocol(DeclGroupSyntax.self), owner.attributes.isEmpty,
                  [.structDecl, .classDecl, .enumDecl, .extensionDecl].contains(item.item.kind) {
            functions = owner.memberBlock.members.compactMap { $0.decl.as(FunctionDeclSyntax.self) }
        } else { continue }
        // 0xff cannot occur in UTF-8. Keep braces and every byte outside them.
        for fn in functions {
            guard let range = skippedBody(fn) else { continue }
            hash.update(data: bytes[offset..<range.lowerBound])
            hash.update(data: Data([0xff]))
            offset = range.upperBound
        }
    }
    hash.update(data: bytes[offset...])
    return Data(hash.finalize())
}

struct Source: Codable, Equatable {
    let raw: Data
    let interface: Data
}
struct Snapshot: Codable {
    let sources: [Source]
    let outputs: [Data]
}

func checksum(_ path: String) throws -> Data {
    guard try fm.attributesOfItem(atPath: path)[.type] as? FileAttributeType == .typeRegular else { throw CocoaError(.fileReadUnknown) }
    let file = try FileHandle(forReadingFrom: URL(fileURLWithPath: path))
    defer { try? file.close() }
    var hash = SHA256()
    while let chunk = try file.read(upToCount: 65536), !chunk.isEmpty { hash.update(data: chunk) }
    return Data(hash.finalize())
}

let args = CommandLine.arguments
if args.count == 1 { print("ready"); exit(0) }
let state = args[1]
let files = Array(args.dropFirst(3).prefix(Int(args[2])!))
let command = args.dropFirst(3 + files.count)
let sources = command.filter { $0.hasSuffix(".swift") }
let fm = FileManager.default
let manifest = URL(fileURLWithPath: state + "/module.json")
let copies = files.indices.map { state + "/product-" + String($0) }

func readBounded(_ url: URL) throws -> Data {
    let file = try FileHandle(forReadingFrom: url)
    defer { try? file.close() }
    let limit = 1024 * 1024
    let data = try file.read(upToCount: limit + 1) ?? Data()
    guard data.count <= limit, try file.offset() == file.seekToEnd() else { throw CocoaError(.fileReadTooLarge) }
    return data
}

func inspect(_ old: [Source]?) throws -> [Source]? {
    var result = [Source]()
    for (index, path) in sources.enumerated() {
        let data = try readBounded(URL(fileURLWithPath: path))
        guard !data.contains(0xff) else { return nil }
        let raw = digest(data)
        if let old, old.count == sources.count, old[index].raw == raw {
            result.append(old[index])
        } else {
            result.append(Source(raw: raw, interface: fingerprint(data)))
        }
    }
    return result
}

func restore(_ old: Snapshot, _ current: [Source]) throws -> Bool {
    guard old.sources.map({ $0.interface }) == current.map({ $0.interface }) else { return false }
    let stage = state + "/restore"
    try fm.createDirectory(atPath: stage, withIntermediateDirectories: false)
    defer { try? fm.removeItem(atPath: stage) }
    let staged = copies.indices.map { stage + "/" + String($0) }
    for (copy, path) in zip(copies, staged) { try fm.copyItem(atPath: copy, toPath: path) }
    guard try staged.map(checksum) == old.outputs, try inspect(current) == current else { return false }
    for (copy, path) in zip(staged, files) {
        try fm.createDirectory(at: URL(fileURLWithPath: path).deletingLastPathComponent(), withIntermediateDirectories: true)
        if fm.fileExists(atPath: path) { try fm.removeItem(atPath: path) }
        try fm.moveItem(atPath: copy, toPath: path)
    }
    return true
}

func save(_ current: [Source]) throws {
    guard try inspect(current) == current else { return }
    for (copy, path) in zip(copies, files) {
        if fm.fileExists(atPath: copy) { try fm.removeItem(atPath: copy) }
        try fm.copyItem(atPath: path, toPath: copy)
    }
    let snapshot = Snapshot(sources: current, outputs: try copies.map(checksum))
    try JSONEncoder().encode(snapshot).write(to: manifest, options: .atomic)
}

let old = try? JSONDecoder().decode(Snapshot.self, from: readBounded(manifest))
let current = try? inspect(old?.sources)
if let old, let current, (try? restore(old, current)) == true { exit(0) }
let compiler = Process()
compiler.executableURL = URL(fileURLWithPath: command.first!)
compiler.arguments = Array(command.dropFirst())
try compiler.run()
compiler.waitUntilExit()
if compiler.terminationStatus != 0 { exit(compiler.terminationStatus) }
try? fm.removeItem(at: manifest)
if let current { try? save(current) }
'''
