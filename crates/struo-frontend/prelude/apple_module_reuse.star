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
    driver = [swift, "-sdk", swiftc["sdk_path"], "-I", host, "-L", host]
    # Probe the actual script: Xcode ships several incompatible SwiftSyntax APIs.
    probe = host_cached_command(
        driver + ["{{struo.command_files}}/Reuse.swift"],
        inputs = [], identity = swiftc["identity"], env = swiftc["env"],
        files = {"Reuse.swift": _APPLE_MODULE_REUSE}, check = False,
    )
    if probe.strip() != "ready":
        return
    script = declare_output("Objects/Reuse.swift")
    write_path(script, _APPLE_MODULE_REUSE)
    return (driver, script, sources, products, compatibility)

def _apple_reuse_framework_module(ctx, action, driver, script, sources, files, compatibility):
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
    action["inputs"] = action["inputs"] + [script]
    action["local_state"] = state
    action["argv"] = driver + [script, state["path"], str(len(files))] + files + argv

_APPLE_MODULE_REUSE = r'''import Foundation
import CryptoKit
import SwiftParser
import SwiftSyntax

func digest(_ data: Data) -> Data { Data(SHA256.hash(data: data)) }

// The module frontend skips non-serialized bodies without nested types.
// Check the entire expression, including siblings of the edited literal.
func literals(_ fn: FunctionDeclSyntax) -> [Range<Int>] {
    let modifiers = ["public", "internal", "private", "fileprivate", "static"]
    guard fn.attributes.isEmpty, fn.modifiers.allSatisfy({ modifiers.contains($0.name.text) }),
          fn.genericParameterClause == nil, fn.genericWhereClause == nil,
          fn.signature.effectSpecifiers == nil, fn.signature.returnClause?.type.trimmedDescription == "Int",
          fn.signature.parameterClause.parameters.allSatisfy({ $0.type.trimmedDescription == "Int" && $0.defaultValue == nil }),
          let body = fn.body, body.statements.count == 1, let item = body.statements.first?.item,
          let expr = item.as(ExprSyntax.self) ?? item.as(ReturnStmtSyntax.self)?.expression else { return [] }
    let parts = expr.as(SequenceExprSyntax.self).map { Array($0.elements) } ?? [expr]
    var ranges = [Range<Int>]()
    for (i, part) in parts.enumerated() {
        if i % 2 == 1 {
            guard let op = part.as(BinaryOperatorExprSyntax.self), ["+", "-", "*"].contains(op.operator.text) else { return [] }
        } else if let token = part.as(IntegerLiteralExprSyntax.self)?.literal,
                  token.text.utf8.allSatisfy({ (48...57).contains($0) }) {
            ranges.append(token.positionAfterSkippingLeadingTrivia.utf8Offset..<token.endPositionBeforeTrailingTrivia.utf8Offset)
        } else if !part.is(DeclReferenceExprSyntax.self) {
            guard let access = part.as(MemberAccessExprSyntax.self),
                  access.base?.is(DeclReferenceExprSyntax.self) == true, access.declName.argumentNames == nil else { return [] }
        }
    }
    return ranges
}

func fingerprint(_ bytes: Data) -> Data {
    guard !bytes.contains(UInt8(ascii: "#")), !bytes.contains(UInt8(ascii: "@")),
          let text = String(data: bytes, encoding: .utf8), text.utf8.elementsEqual(bytes) else { return digest(bytes) }
    let tree = Parser.parse(source: text)
    guard !tree.hasError else { return digest(bytes) }
    var masked = bytes
    for item in tree.statements {
        let functions: [FunctionDeclSyntax]
        if let fn = item.item.as(FunctionDeclSyntax.self) {
            functions = [fn]
        } else if let owner = item.item.as(StructDeclSyntax.self), owner.genericParameterClause == nil {
            functions = owner.memberBlock.members.compactMap { $0.decl.as(FunctionDeclSyntax.self) }
        } else { continue }
        // 0xff cannot occur in valid UTF-8. Keep every offset and trivia byte.
        for fn in functions {
            for range in literals(fn) { for index in range { masked[index] = 0xff } }
        }
    }
    return digest(masked)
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
