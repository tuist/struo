import Foundation
import Struo

public enum StruoError: Error, Equatable, LocalizedError {
    case invalidUTF8
    case api(String)

    public var errorDescription: String? {
        switch self {
        case .invalidUTF8: return "the text exchanged with Struo is not valid UTF-8"
        case let .api(message): return message
        }
    }
}

/// Cache and execution providers that override the ones a workspace and the user's
/// configuration declare.
public struct StruoInfrastructure: Encodable, Sendable, CustomStringConvertible,
    CustomDebugStringConvertible, CustomReflectable
{
    /// By name, the arguments `infrastructure(...)` takes in `struo.star`, with its `kind`.
    public var providers: [String: [String: StruoValue]]
    /// A provider's name, or a dictionary as `use_infrastructure(cache = ...)` takes.
    public var cache: StruoValue?
    /// A provider's name, or a dictionary as `use_infrastructure(execution = ...)` takes.
    public var execution: StruoValue?
    /// Values for environment variables that providers read. They replace the variables of this
    /// process, for one cache only.
    public var credentials: [String: String]

    public init(
        providers: [String: [String: StruoValue]] = [:],
        cache: StruoValue? = nil,
        execution: StruoValue? = nil,
        credentials: [String: String] = [:]
    ) {
        self.providers = providers
        self.cache = cache
        self.execution = execution
        self.credentials = credentials
    }

    /// Names the providers and leaves out the credentials.
    public var description: String {
        "StruoInfrastructure(providers: \(providers.keys.sorted()))"
    }

    public var debugDescription: String { description }

    public var customMirror: Mirror {
        Mirror(self, children: ["providers": providers.keys.sorted()])
    }
}

public struct StruoCache: Sendable {
    private let localCacheRoot: String?
    private let workspaceRoot: String?
    private let infrastructure: StruoInfrastructure?

    /// Creates a cache client backed by the default base-directory cache location.
    ///
    /// The local cache root is `$XDG_CACHE_HOME/struo/cas` when
    /// `XDG_CACHE_HOME` is set, and `$HOME/.cache/struo/cas` otherwise.
    public init() {
        self.localCacheRoot = nil
        self.workspaceRoot = nil
        self.infrastructure = nil
    }

    /// Creates a cache client backed by a caller-owned local root.
    public init(localCacheRoot: URL) {
        self.localCacheRoot = localCacheRoot.path
        self.workspaceRoot = nil
        self.infrastructure = nil
    }

    /// Creates a cache client using the effective provider for a workspace.
    public init(workspaceRoot: URL) {
        self.localCacheRoot = nil
        self.workspaceRoot = workspaceRoot.path
        self.infrastructure = nil
    }

    /// Creates a cache client whose providers the program chooses.
    ///
    /// Builds and commands that use this cache find the providers too.
    ///
    /// - Parameters:
    ///   - infrastructure: The providers and their credentials.
    ///   - localCacheRoot: Where local entries are kept, instead of the default location.
    public init(infrastructure: StruoInfrastructure, localCacheRoot: URL? = nil) {
        self.localCacheRoot = localCacheRoot?.path
        self.workspaceRoot = nil
        self.infrastructure = infrastructure
    }

    /// Creates a cache client for a workspace, with infrastructure that overrides what the
    /// workspace and the environment choose.
    public init(workspaceRoot: URL, infrastructure: StruoInfrastructure) {
        self.localCacheRoot = nil
        self.workspaceRoot = workspaceRoot.path
        self.infrastructure = infrastructure
    }

    /// Returns the linked Struo version.
    public var version: String {
        guard let raw = struo_version() else {
            return ""
        }
        defer { struo_string_free(raw) }
        return String(cString: raw)
    }

    /// Returns the content digest for bytes without writing them to the cache.
    public func digest(bytes: Data) async throws -> String {
        try await runAsync {
            return try bytes.withUnsafeBytes { buffer in
                let pointer = buffer.bindMemory(to: UInt8.self).baseAddress
                if let pointer {
                    return try decodeStringResponse(
                        struo_digest_bytes(pointer, buffer.count)
                    )
                }
                return try decodeStringResponse(struo_digest_bytes(nil, 0))
            }
        }
    }

    /// Stores bytes and returns their content digest.
    @discardableResult
    public func putBlob(_ bytes: Data) async throws -> String {
        let request = BlobPutRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            bytes: Array(bytes)
        )
        return try await decodeRequestAsync(request, with: struo_cache_put_blob_json, as: String.self)
    }

    /// Stores a file without loading its complete contents into Swift memory.
    @discardableResult
    public func putBlob(contentsOf url: URL) async throws -> String {
        let request = FilePutRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            path: url.path
        )
        return try await decodeRequestAsync(request, with: struo_cache_put_file_json, as: String.self)
    }

    /// Reads bytes for a digest.
    public func getBlob(_ digest: String) async throws -> Data {
        let request = DigestRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            digest: digest
        )
        let response = try await decodeRequestAsync(request, with: struo_cache_get_blob_json, as: BlobResponse.self)
        return Data(response.bytes)
    }

    /// Materializes a blob at a file location and returns the number of bytes written.
    @discardableResult
    public func getBlob(_ digest: String, writeTo url: URL) async throws -> UInt64 {
        let request = BlobFileRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            digest: digest,
            path: url.path
        )
        return try await decodeRequestAsync(
            request,
            with: struo_cache_get_blob_to_file_json,
            as: UInt64.self
        )
    }

    /// Stores a file or a whole directory and returns the digest an action input takes.
    @discardableResult
    public func putTree(at url: URL) async throws -> String {
        let request = FilePutRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            path: url.path
        )
        return try await decodeRequestAsync(request, with: struo_cache_put_tree_json, as: String.self)
    }

    /// Restores a stored file or directory, such as an action output, at a file location.
    public func getTree(_ digest: String, writeTo url: URL) async throws {
        let request = BlobFileRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            digest: digest,
            path: url.path
        )
        _ = try await decodeRequestAsync(request, with: struo_cache_get_tree_json, as: Bool.self)
    }

    /// Returns whether a blob exists.
    public func hasBlob(_ digest: String) async throws -> Bool {
        let request = DigestRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            digest: digest
        )
        return try await decodeRequestAsync(request, with: struo_cache_has_blob_json, as: Bool.self)
    }

    /// Stores a cached result for an action digest.
    @discardableResult
    public func putActionResult(_ result: StruoActionResult, for actionDigest: String) async throws -> Bool {
        let request = ActionResultPutRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            actionDigest: actionDigest,
            result: result
        )
        return try await decodeRequestAsync(request, with: struo_cache_put_action_result_json, as: Bool.self)
    }

    /// Returns a cached result when one exists.
    public func getActionResult(_ actionDigest: String) async throws -> StruoActionResult? {
        let request = ActionDigestRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            actionDigest: actionDigest
        )
        return try await decodeRequestAsync(
            request,
            with: struo_cache_get_action_result_json,
            as: StruoActionResult?.self
        )
    }

    /// Removes one cached action result.
    @discardableResult
    public func forgetAction(_ actionDigest: String) async throws -> Bool {
        let request = ActionDigestRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            actionDigest: actionDigest
        )
        return try await decodeRequestAsync(request, with: struo_cache_forget_action_json, as: Bool.self)
    }

    /// Returns local cache statistics.
    public func stats() async throws -> StruoCacheStats {
        let request = CacheRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure
        )
        return try await decodeRequestAsync(request, with: struo_cache_stats_json, as: StruoCacheStats.self)
    }

    /// Removes the least recently used local entries until the cache holds at most `maxBytes`.
    ///
    /// Entries used within the last hour are kept.
    @discardableResult
    public func collectGarbage(maxBytes: UInt64) async throws -> StruoGarbageReport {
        let request = CollectGarbageRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            maxBytes: maxBytes
        )
        return try await decodeRequestAsync(
            request,
            with: struo_cache_collect_garbage_json,
            as: StruoGarbageReport.self
        )
    }

    fileprivate func submission(_ build: BuildRequest) -> SubmitBuildRequest {
        SubmitBuildRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            build: build
        )
    }

    fileprivate func submission(_ action: StruoAction, on compute: StruoCompute) -> SubmitRequest {
        SubmitRequest(
            localCacheRoot: localCacheRoot,
            workspaceRoot: workspaceRoot,
            infrastructure: infrastructure,
            provider: compute.provider,
            pool: compute.pool,
            stateRoot: compute.stateRoot?.path,
            action: action
        )
    }
}

/// Runs commands on a remote execution provider, with results cached.
///
/// `stateRoot` keeps cleanup records for remote sandboxes in a directory of your
/// choice instead of the user's data directory.
public struct StruoCompute: Sendable {
    fileprivate let provider: String?
    fileprivate let pool: [StruoProvider]
    fileprivate let stateRoot: URL?

    /// Uses the execution provider chosen by the cache's infrastructure or workspace,
    /// or the one named `provider` there.
    public init(provider: String? = nil, stateRoot: URL? = nil) {
        self.provider = provider
        self.pool = []
        self.stateRoot = stateRoot
    }

    /// Uses these providers, in order of preference, without a workspace.
    public init(pool: [StruoProvider], stateRoot: URL? = nil) {
        self.provider = nil
        self.pool = pool
        self.stateRoot = stateRoot
    }

    /// Runs a command, or returns its cached result.
    ///
    /// Cancelling the surrounding task stops the command and throws `CancellationError`.
    public func run(_ action: StruoAction, cache: StruoCache) async throws -> StruoRun {
        let submitted = try await decodeRequestAsync(
            cache.submission(action, on: self),
            with: struo_compute_submit_json,
            as: SubmittedOperation.self
        )
        guard case let .done(run) = try await finish(submitted) else {
            throw CancellationError()
        }
        return run
    }
}

/// Targets to build and how they depend on each other.
///
/// A target has the same cache key as the same one in `struo.star`, so programs
/// and the command line reuse each other's results.
public struct StruoGraph: Sendable {
    /// Where a build runs its commands.
    public enum Execution: Sendable {
        /// This machine.
        case local
        /// The provider the cache's infrastructure chooses, or else the workspace.
        case workspaceProvider
        /// The infrastructure with this name in either.
        case infrastructure(String)
        /// This provider.
        case provider(StruoProvider)
    }

    private let root: URL?
    private let hosted: HostedSnapshot?
    private var targets: [[String: StruoValue]]?

    /// An empty graph whose targets read their files below `root`.
    ///
    /// If `root` holds a `struo.star`, its settings and target kinds apply, but not its targets.
    public init(root: URL) {
        self.root = root
        self.hosted = nil
        self.targets = []
    }

    /// A workspace directory or its struo.star file. Name what to build when you build it.
    public init(workspaceRoot: URL) {
        self.root = workspaceRoot
        self.hosted = nil
        self.targets = nil
    }

    /// Evaluate source as struo.star with named modules and inputs from files.
    public init(starlark source: String, files: [String: StruoValue] = [:]) throws {
        guard files["struo.star"] == nil else { throw StruoError.api("supply struo.star only once") }
        var entries = files
        entries["struo.star"] = .string(source)
        self.init(files: entries)
    }

    /// A trusted snapshot. Loads struo.star if present, otherwise accepts targets. Requires a cache.
    public init(files: [String: StruoValue]) {
        self.root = nil
        self.hosted = HostedSnapshot(files: files)
        self.targets = files["struo.star"] == nil ? [] : nil
    }

    /// Adds a target with the arguments its kind takes in `struo.star`.
    ///
    /// The part of `name` before its last `/` is the directory its files are relative to.
    /// The targets of a graph from a workspace come from its `struo.star`, so it takes no more.
    public mutating func add(_ kind: String, _ name: String, _ arguments: [String: StruoValue] = [:]) {
        precondition(targets != nil, "the targets of a workspace are declared in its struo.star")
        var target = arguments
        target["kind"] = .string(kind)
        target["name"] = .string(name)
        targets = (targets ?? []) + [target]
    }

    /// Builds targets and returns them by name, or throws a `StruoBuildFailure`.
    ///
    /// Cancelling the surrounding task stops the build and throws `CancellationError`. A provider may
    /// finish a command it has already started.
    ///
    /// - Parameters:
    ///   - names: What to build, with its dependencies. By default, every target added to the graph.
    ///   - cache: Used instead of the cache the graph's root configures.
    ///   - config: Build settings, as `--config` takes.
    ///   - memoryLimit: Bytes of memory to reserve for work on this machine. Builds share two thirds
    ///     of its memory, and one waits until its part is free. The default is a quarter of that, and
    ///     at least 1 GiB, on a provider, and all of it on this machine.
    ///   - onEvent: Called with progress. The build stops when this throws.
    @discardableResult
    public func build(
        _ names: [String] = [],
        on execution: Execution = .local,
        cache: StruoCache? = nil,
        config: [String: String] = [:],
        memoryLimit: UInt64? = nil,
        onEvent: @Sendable (StruoBuildEvent) throws -> Void = { _ in }
    ) async throws -> [String: StruoBuiltTarget] {
        if hosted != nil && cache == nil {
            throw StruoError.api("a hosted graph requires a StruoCache")
        }
        let build = BuildRequest(
            root: root?.path,
            hosted: hosted,
            targets: targets.map { .array($0.map(StruoValue.dictionary)) } ?? .null,
            select: names,
            remote: execution,
            config: config,
            memoryLimit: memoryLimit
        )
        let submitted = try await decodeRequestAsync(
            cache?.submission(build) ?? SubmitBuildRequest(
                    localCacheRoot: nil,
                    workspaceRoot: nil,
                    infrastructure: nil,
                    build: build
                ),
            with: struo_build_submit_json,
            as: SubmittedOperation.self
        )
        switch try await finish(submitted, onEvent: onEvent) {
        case let .built(targets):
            return Dictionary(targets.map { ($0.target, $0) }) { first, _ in first }
        case let .failed(failure):
            throw failure
        case .running, .done, .cancelled:
            throw CancellationError()
        }
    }
}

/// Something that happened during `StruoGraph.build`.
public enum StruoBuildEvent: Decodable, Sendable, Equatable {
    public enum Stream: String, Decodable, Sendable {
        case stdout, stderr
    }

    /// The build found `count` more targets to build, dependencies included.
    case planned(count: Int)
    case targetStarted(target: String)
    case actionFinished(
        target: String, name: String, succeeded: Bool, cached: Bool, exitCode: Int32, duration: TimeInterval
    )
    case targetFinished(target: String, succeeded: Bool, cached: Bool, duration: TimeInterval)
    /// Text the running commands printed. Commands that run at the same time share one log.
    case log(stream: Stream, text: String)
    /// Events were lost because they came faster than they were read.
    case dropped(count: Int)
    /// An event this version of the package does not know.
    case unknown(String)

    private enum CodingKeys: String, CodingKey {
        case event, count, target, name, succeeded, cached, exitCode, durationMs, stream, text
    }

    public init(from decoder: Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        func target() throws -> String { try fields.decode(String.self, forKey: .target) }
        func flag(_ key: CodingKeys) throws -> Bool { try fields.decode(Bool.self, forKey: key) }
        func duration() throws -> TimeInterval { try fields.decode(Double.self, forKey: .durationMs) / 1000 }
        let event = try fields.decode(String.self, forKey: .event)
        switch event {
        case "planned":
            self = .planned(count: try fields.decode(Int.self, forKey: .count))
        case "target_started":
            self = .targetStarted(target: try target())
        case "action_finished":
            self = .actionFinished(
                target: try target(),
                name: try fields.decode(String.self, forKey: .name),
                succeeded: try flag(.succeeded),
                cached: try flag(.cached),
                exitCode: try fields.decode(Int32.self, forKey: .exitCode),
                duration: try duration()
            )
        case "target_finished":
            self = .targetFinished(
                target: try target(),
                succeeded: try flag(.succeeded),
                cached: try flag(.cached),
                duration: try duration()
            )
        case "log":
            self = .log(
                stream: try fields.decode(Stream.self, forKey: .stream),
                text: try fields.decode(String.self, forKey: .text)
            )
        case "dropped":
            self = .dropped(count: try fields.decode(Int.self, forKey: .count))
        default:
            self = .unknown(event)
        }
    }
}

/// A target that `StruoGraph.build` built.
public struct StruoBuiltTarget: Decodable, Sendable, Equatable {
    public let target: String
    public let kind: String
    public let cached: Bool
    public let actionDigest: String
    /// Output paths relative to the graph's root, with the digest `StruoCache.getTree` restores each
    /// from, or `nil` when it is not in the cache.
    public let outputs: [String: String?]
}

/// Why a graph could not be built.
public struct StruoBuildFailure: Error, Decodable, Sendable, Equatable, LocalizedError {
    /// What to react to, such as `.unavailable`. A later version can add kinds.
    public struct Kind: RawRepresentable, Decodable, Sendable, Hashable {
        public let rawValue: String

        public init(rawValue: String) { self.rawValue = rawValue }

        /// The graph, or the choice of what to build, needs fixing.
        public static let invalidGraph = Kind(rawValue: "invalid_graph")
        /// A target of a valid graph did not build.
        public static let buildFailed = Kind(rawValue: "build_failed")
        /// The cache or the provider did not answer. Trying again may work.
        public static let unavailable = Kind(rawValue: "unavailable")
        /// Credentials were rejected.
        public static let refused = Kind(rawValue: "refused")
        /// Credentials are missing.
        public static let unauthenticated = Kind(rawValue: "unauthenticated")
        /// The workspace or the choice of provider needs fixing.
        public static let misconfigured = Kind(rawValue: "misconfigured")
    }

    public let kind: Kind
    /// Written for people, with the output of a command that failed.
    public let message: String
    /// Names the mistake in a graph, such as `unknown_target_kind`.
    public let code: String?
    /// The target at fault, when it is known.
    public let target: String?
    public let attribute: String?
    public let repairs: [String]

    public var errorDescription: String? { message }
}

/// Waits for an operation, and cancels it when the surrounding task is cancelled or `onEvent` throws.
///
/// Polls without waiting in the library, because a wait there would hold one of the few threads Swift
/// runs every task on.
private func finish(
    _ submitted: SubmittedOperation,
    onEvent: @Sendable (StruoBuildEvent) throws -> Void = { _ in }
) async throws -> OperationState {
    let request = OperationRequest(operation: submitted.operation)
    var delay: UInt64 = 2_000_000
    while true {
        let update = try decodeRequest(request, with: struo_operation_wait_json, as: OperationUpdate.self)
        do {
            try update.events.forEach(onEvent)
            guard case .running = update.state else {
                return update.state
            }
            try await Task.sleep(nanoseconds: delay)
        } catch {
            // Reports an unknown operation when it had already ended.
            _ = try? decodeRequest(request, with: struo_operation_cancel_json, as: OperationUpdate.self)
            throw error
        }
        delay = update.events.isEmpty ? min(delay * 2, 100_000_000) : 2_000_000
    }
}

/// An execution provider: its name, the kind of service, and what that kind needs.
public struct StruoProvider: Encodable, Sendable {
    public var provider: String
    public var executor: String?
    public var environment: String?
    public var account: String?
    public var project: String?
    public var properties: [String: StruoValue]

    public init(
        _ provider: String,
        executor: String? = nil,
        environment: String? = nil,
        account: String? = nil,
        project: String? = nil,
        properties: [String: StruoValue] = [:]
    ) {
        self.provider = provider
        self.executor = executor
        self.environment = environment
        self.account = account
        self.project = project
        self.properties = properties
    }
}

/// An argument of a target or a property of a provider, written as a Swift literal.
public enum StruoValue: Encodable, Sendable, Equatable {
    case string(String)
    case integer(Int64)
    case double(Double)
    case bool(Bool)
    case array([StruoValue])
    case dictionary([String: StruoValue])
    case null

    /// A binary file in a graph snapshot.
    public static func bytes(_ data: Data, executable: Bool = false) -> StruoValue {
        ["base64": .string(data.base64EncodedString()), "executable": .bool(executable)]
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case let .string(value): try container.encode(value)
        case let .integer(value): try container.encode(value)
        case let .double(value): try container.encode(value)
        case let .bool(value): try container.encode(value)
        case let .array(value): try container.encode(value)
        case let .dictionary(value): try container.encode(value)
        case .null: try container.encodeNil()
        }
    }
}

extension StruoValue: ExpressibleByStringLiteral, ExpressibleByIntegerLiteral, ExpressibleByFloatLiteral,
    ExpressibleByBooleanLiteral, ExpressibleByArrayLiteral, ExpressibleByDictionaryLiteral
{
    public init(stringLiteral value: String) { self = .string(value) }
    public init(integerLiteral value: Int64) { self = .integer(value) }
    public init(floatLiteral value: Double) { self = .double(value) }
    public init(booleanLiteral value: Bool) { self = .bool(value) }
    public init(arrayLiteral elements: StruoValue...) { self = .array(elements) }
    public init(dictionaryLiteral elements: (String, StruoValue)...) {
        self = .dictionary(Dictionary(elements) { _, last in last })
    }
}

/// One command, its inputs by content digest, and the outputs it declares.
public struct StruoAction: Encodable, Sendable {
    public enum CachePolicy: String, Encodable, Sendable {
        /// Return a cached result when one exists and store a new successful one.
        case readWrite = "read_write"
        /// Always run, then store a successful result.
        case writeOnly = "write_only"
        /// Always run and store no result.
        case off
    }

    /// The program and its separate arguments.
    public var argv: [String]
    /// Nothing else from your process's environment reaches the command.
    public var env: [String: String]
    /// Directory to run in, relative to the action root.
    public var cwd: String?
    /// Paths relative to the action root, mapped to digests from `putTree(at:)`.
    public var inputs: [String: String]
    /// Files and directories the command produces.
    public var outputs: [String]
    /// Providers that cannot supply the CPUs or memory are skipped.
    public var cpus: Int?
    public var memoryBytes: UInt64?
    /// Seconds after which the command is stopped.
    public var timeout: TimeInterval?
    /// Such as `linux/aarch64`.
    public var platform: String?
    public var cachePolicy: CachePolicy
    /// Also use providers that do not declare their machine size.
    public var acceptUndeclaredSize: Bool

    public init(
        _ argv: [String],
        env: [String: String] = [:],
        cwd: String? = nil,
        inputs: [String: String] = [:],
        outputs: [String] = [],
        cpus: Int? = nil,
        memoryBytes: UInt64? = nil,
        timeout: TimeInterval? = nil,
        platform: String? = nil,
        cachePolicy: CachePolicy = .readWrite,
        acceptUndeclaredSize: Bool = false
    ) {
        self.argv = argv
        self.env = env
        self.cwd = cwd
        self.inputs = inputs
        self.outputs = outputs
        self.cpus = cpus
        self.memoryBytes = memoryBytes
        self.timeout = timeout
        self.platform = platform
        self.cachePolicy = cachePolicy
        self.acceptUndeclaredSize = acceptUndeclaredSize
    }

    private enum CodingKeys: String, CodingKey {
        case argv, env, cwd, inputs, outputs, cpus, memoryBytes, platform, cachePolicy, acceptUndeclaredSize
        case timeout = "timeoutMs"
    }

    public func encode(to encoder: Encoder) throws {
        let milliseconds = try timeout.map { seconds in
            guard seconds > 0, let milliseconds = UInt64(exactly: (seconds * 1000).rounded(.up)) else {
                throw StruoError.api("timeout must be a positive number of seconds, but it is \(seconds)")
            }
            return milliseconds
        }
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(argv, forKey: .argv)
        try container.encode(env, forKey: .env)
        try container.encodeIfPresent(cwd, forKey: .cwd)
        try container.encode(inputs, forKey: .inputs)
        try container.encode(outputs, forKey: .outputs)
        try container.encodeIfPresent(cpus, forKey: .cpus)
        try container.encodeIfPresent(memoryBytes, forKey: .memoryBytes)
        try container.encodeIfPresent(milliseconds, forKey: .timeout)
        try container.encodeIfPresent(platform, forKey: .platform)
        try container.encode(cachePolicy, forKey: .cachePolicy)
        try container.encode(acceptUndeclaredSize, forKey: .acceptUndeclaredSize)
    }
}

/// The outcome of `StruoCompute.run(_:cache:)`.
public struct StruoRun: Decodable, Sendable, Equatable {
    public let actionDigest: String
    /// Name of the infrastructure that ran the command or held its result.
    public let placement: String
    public let cached: Bool
    public let result: StruoActionResult
}

public struct StruoGarbageReport: Decodable, Sendable, Equatable {
    public let bytesBefore: UInt64
    public let bytesAfter: UInt64
    public let removed: UInt64
}

public struct StruoActionKey: Sendable {
    private let namespace: String
    private var inputs: [ActionKeyInputRequest]

    public init(namespace: String) {
        self.namespace = namespace
        self.inputs = []
    }

    public mutating func add(bytes: Data, label: String) {
        inputs.append(
            ActionKeyInputRequest(
                kind: "bytes",
                label: label,
                bytes: Array(bytes),
                digest: nil
            )
        )
    }

    public mutating func add(digest: String, label: String) {
        inputs.append(
            ActionKeyInputRequest(
                kind: "digest",
                label: label,
                bytes: nil,
                digest: digest
            )
        )
    }

    public func digest() async throws -> String {
        let request = ActionKeyRequest(namespace: namespace, inputs: inputs)
        return try await decodeRequestAsync(request, with: struo_action_key_json, as: String.self)
    }
}

public struct StruoActionResult: Codable, Sendable, Equatable {
    public var exitCode: Int32
    public var stdout: String?
    public var stderr: String?
    public var outputs: [String: String]

    public init(
        exitCode: Int32,
        stdout: String? = nil,
        stderr: String? = nil,
        outputs: [String: String] = [:]
    ) {
        self.exitCode = exitCode
        self.stdout = stdout
        self.stderr = stderr
        self.outputs = outputs
    }

    public init(from decoder: Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        exitCode = try fields.decode(Int32.self, forKey: .exitCode)
        stdout = try fields.decodeIfPresent(String.self, forKey: .stdout)
        stderr = try fields.decodeIfPresent(String.self, forKey: .stderr)
        // Struo leaves out empty outputs.
        outputs = try fields.decodeIfPresent([String: String].self, forKey: .outputs) ?? [:]
    }
}

public struct StruoCacheStats: Decodable, Sendable, Equatable {
    public let blobCount: UInt64
    public let blobBytes: UInt64
    public let actionCount: UInt64
    public let actionBytes: UInt64
}

private typealias CJSONFunction = @convention(c) (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>?

private struct CacheRequest: Encodable, Sendable {
    let localCacheRoot: String?
    let workspaceRoot: String?
    let infrastructure: StruoInfrastructure?
}

private struct BlobPutRequest: Encodable, Sendable {
    let localCacheRoot: String?
    let workspaceRoot: String?
    let infrastructure: StruoInfrastructure?
    let bytes: [UInt8]
}

private struct FilePutRequest: Encodable, Sendable {
    let localCacheRoot: String?
    let workspaceRoot: String?
    let infrastructure: StruoInfrastructure?
    let path: String
}

private struct BlobResponse: Decodable, Sendable {
    let bytes: [UInt8]
}

private struct DigestRequest: Encodable, Sendable {
    let localCacheRoot: String?
    let workspaceRoot: String?
    let infrastructure: StruoInfrastructure?
    let digest: String
}

private struct BlobFileRequest: Encodable, Sendable {
    let localCacheRoot: String?
    let workspaceRoot: String?
    let infrastructure: StruoInfrastructure?
    let digest: String
    let path: String
}

private struct ActionResultPutRequest: Encodable, Sendable {
    let localCacheRoot: String?
    let workspaceRoot: String?
    let infrastructure: StruoInfrastructure?
    let actionDigest: String
    let result: StruoActionResult
}

private struct ActionDigestRequest: Encodable, Sendable {
    let localCacheRoot: String?
    let workspaceRoot: String?
    let infrastructure: StruoInfrastructure?
    let actionDigest: String
}

private struct CollectGarbageRequest: Encodable, Sendable {
    let localCacheRoot: String?
    let workspaceRoot: String?
    let infrastructure: StruoInfrastructure?
    let maxBytes: UInt64
}

private struct SubmitRequest: Encodable, Sendable {
    let localCacheRoot: String?
    let workspaceRoot: String?
    let infrastructure: StruoInfrastructure?
    let provider: String?
    let pool: [StruoProvider]
    let stateRoot: String?
    let action: StruoAction
}

private struct SubmittedOperation: Decodable, Sendable {
    let operation: UInt64
}

private struct OperationRequest: Encodable, Sendable {
    let operation: UInt64
}

private struct SubmitBuildRequest: Encodable, Sendable {
    let localCacheRoot: String?
    let workspaceRoot: String?
    let infrastructure: StruoInfrastructure?
    let build: BuildRequest
}

private struct HostedSnapshot: Encodable, Sendable {
    let version = 1
    let files: [String: StruoValue]
}

private struct BuildRequest: Encodable, Sendable {
    let root: String?
    let hosted: HostedSnapshot?
    let targets: StruoValue
    let select: [String]
    let remote: StruoGraph.Execution
    let config: [String: String]
    let memoryLimit: UInt64?
}

extension StruoGraph.Execution: Encodable {
    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .local: try container.encode(false)
        case .workspaceProvider: try container.encode(true)
        case let .infrastructure(name): try container.encode(name)
        case let .provider(provider): try container.encode(provider)
        }
    }
}

private enum OperationState: Sendable {
    case running
    case done(StruoRun)
    case built([StruoBuiltTarget])
    case failed(StruoBuildFailure)
    case cancelled
}

private struct OperationUpdate: Decodable, Sendable {
    let state: OperationState
    let events: [StruoBuildEvent]

    private enum CodingKeys: String, CodingKey {
        case state, events, targets, failure
    }

    private enum State: String, Decodable {
        case running, done, built, failed, cancelled
    }

    init(from decoder: Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        events = try fields.decodeIfPresent([StruoBuildEvent].self, forKey: .events) ?? []
        switch try fields.decode(State.self, forKey: .state) {
        case .running: state = .running
        case .cancelled: state = .cancelled
        case .done: state = .done(try StruoRun(from: decoder))
        case .built: state = .built(try fields.decode([StruoBuiltTarget].self, forKey: .targets))
        case .failed: state = .failed(try fields.decode(StruoBuildFailure.self, forKey: .failure))
        }
    }
}

private struct ActionKeyRequest: Encodable, Sendable {
    let namespace: String
    let inputs: [ActionKeyInputRequest]
}

private struct ActionKeyInputRequest: Encodable, Sendable {
    let kind: String
    let label: String
    let bytes: [UInt8]?
    let digest: String?
}

private enum StruoResponse<Value: Decodable>: Decodable {
    case ok(Value)
    case error(String)

    private enum CodingKeys: String, CodingKey {
        case status
        case value
        case message
    }

    private enum Status: String, Decodable {
        case ok
        case error
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        switch try container.decode(Status.self, forKey: .status) {
        case .ok:
            self = .ok(try container.decode(Value.self, forKey: .value))
        case .error:
            self = .error(try container.decode(String.self, forKey: .message))
        }
    }
}

private extension JSONEncoder {
    static var struo: JSONEncoder {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        return encoder
    }
}

private extension JSONDecoder {
    static var struo: JSONDecoder {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return decoder
    }
}

private func runAsync<Value: Sendable>(
    _ operation: @escaping @Sendable () throws -> Value
) async throws -> Value {
    try Task.checkCancellation()
    let task = Task(operation: operation)
    return try await withTaskCancellationHandler {
        try await task.value
    } onCancel: {
        task.cancel()
    }
}

private func decodeRequestAsync<Request: Encodable & Sendable, Value: Decodable & Sendable>(
    _ request: Request,
    with function: CJSONFunction,
    as type: Value.Type
) async throws -> Value {
    try await runAsync {
        try decodeRequest(request, with: function, as: type)
    }
}

private func decodeRequest<Request: Encodable, Value: Decodable>(
    _ request: Request,
    with function: CJSONFunction,
    as type: Value.Type
) throws -> Value {
    let json = try JSONEncoder.struo.encode(request)
    guard let requestJSON = String(data: json, encoding: .utf8) else {
        throw StruoError.invalidUTF8
    }
    return try requestJSON.withCString { pointer in
        try decodeResponse(function(pointer), as: Value.self)
    }
}

private func decodeStringResponse(_ raw: UnsafeMutablePointer<CChar>?) throws -> String {
    try decodeResponse(raw, as: String.self)
}

private func decodeResponse<Value: Decodable>(
    _ raw: UnsafeMutablePointer<CChar>?,
    as type: Value.Type
) throws -> Value {
    guard let raw else {
        throw StruoError.invalidUTF8
    }
    defer { struo_string_free(raw) }
    let json = String(cString: raw)
    let data = Data(json.utf8)
    switch try JSONDecoder.struo.decode(StruoResponse<Value>.self, from: data) {
    case let .ok(value):
        return value
    case let .error(message):
        throw StruoError.api(message)
    }
}
