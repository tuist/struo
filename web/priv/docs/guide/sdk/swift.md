# Swift SDK

The Swift SDK brings Struo's cache, graphs and execution providers to macOS and iOS, with `async` methods throughout. An app can keep data that took time to generate, and a tool on the Mac can build a graph on the spot. An iOS app can't start other programs, so it builds graphs only on an execution provider.

## Installation

Reference the released XCFramework from your package manifest with a
[Swift Package Manager](https://www.swift.org/documentation/package-manager/)
binary target:

```swift
// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "MyPackage",
    products: [
        .library(name: "MyPackage", targets: ["MyPackage"]),
    ],
    targets: [
        .target(
            name: "MyPackage",
            dependencies: ["Struo"]
        ),
        .binaryTarget(
            name: "Struo",
            url: "https://github.com/tuist/struo/releases/download/<version>/Struo.xcframework.zip",
            checksum: "<checksum>"
        ),
    ]
)
```

Replace `<version>` with the [Struo release](https://github.com/tuist/struo/releases) you want
to use. The checksum is published next to the release asset and can also be
computed locally with `swift package compute-checksum Struo.xcframework.zip`.

Vendor the `Struo.swift` wrapper that ships with the matching release tag into
the Swift target that depends on `Struo`. The wrapper provides the types on this
page.

## Quick start

Store a first blob in the default local cache and read it back:

```swift
import Foundation
import Struo

func example() async throws {
    let cache = StruoCache()
    let digest = try await cache.putBlob(Data("hello".utf8))
    let bytes = try await cache.getBlob(digest)

    assert(bytes == Data("hello".utf8))
}
```

### Open a cache

`StruoCache` is the cache client. Choose the initializer by which
cache you want to use. All operations that touch storage are `async throws`.

| API | Use |
| --- | --- |
| `init()` | Opens the [default local cache](/reference/sdk#choose-a-cache). |
| `init(localCacheRoot:)` | Opens an isolated local cache at a caller-owned file URL. |
| `init(workspaceRoot:)` | Opens the cache the command line uses for the workspace at this file URL. |
| `init(infrastructure:localCacheRoot:)`, `init(workspaceRoot:infrastructure:)` | Opens the cache your program [describes](#set-infrastructure-at-run-time), alone or with a local root or a workspace. |
| `version` | Returns the linked Struo version. |

### Set infrastructure at run time

Pass `infrastructure` to choose the shared cache and the execution provider in your program, and to
supply their credentials. The last line builds a [graph](#build-a-graph) there:

```swift
let cache = StruoCache(
    infrastructure: StruoInfrastructure(
        providers: [
            "farm": [
                "kind": "reapi",
                "url": "grpcs://build.example.com",
                "platform": ["OSFamily": "linux"],
                "auth": ["kind": "bearer", "token_env": "FARM_TOKEN"],
            ]
        ],
        cache: "farm",
        execution: "farm",
        credentials: ["FARM_TOKEN": token]
    )
)

let targets = try await graph.build(on: .workspaceProvider, cache: cache)
```

It overrides what a workspace declares, for this cache and for the builds and commands that use it. See
[infrastructure at run time](/reference/sdk#infrastructure-at-run-time) for the fields.

## Blobs

A blob is any data you store, such as a file or a log. Storing it returns a digest,
a fingerprint of the content, which you use to read it back. Digests are lowercase
hexadecimal strings.

| API | Use |
| --- | --- |
| `digest(bytes:)` | Returns the content digest for bytes without writing them to the cache. |
| `putBlob(_:)` | Stores bytes and returns their content digest. |
| `putBlob(contentsOf:)` | Stores a file without loading its complete contents into Swift memory. |
| `getBlob(_:)` | Reads bytes for a digest. |
| `getBlob(_:writeTo:)` | Writes a blob to a file URL and returns its byte count. |
| `hasBlob(_:)` | Returns whether a blob exists. |
| `putTree(at:)` | Stores a file or directory and returns the digest a command's input takes. |
| `getTree(_:writeTo:)` | Restores a stored file or directory, such as a command's output. |

Prefer the file methods for logs, archives, compiler outputs, and other
payloads whose size is not tightly bounded.

## Action keys and results

An action key identifies one piece of work by everything that affects its result.
`StruoActionKey` builds one from labeled inputs. Add the inputs in the same order
every time, because the order is part of the key:

```swift
let cache = StruoCache(workspaceRoot: workspaceURL)
let source = try await cache.putBlob(contentsOf: sourceURL)
var key = StruoActionKey(namespace: "example.compile")
key.add(bytes: Data("swiftc".utf8), label: "compiler")
key.add(digest: source, label: "source")
let actionDigest = try await key.digest()
```

After your code does the work, store its result under the key. A result holds an exit
code and the digests of the output, the error output, and any files:

```swift
let stdout = try await cache.putBlob(Data("compiled".utf8))
let result = StruoActionResult(exitCode: 0, stdout: stdout)
try await cache.putActionResult(result, for: actionDigest)
let cached = try await cache.getActionResult(actionDigest)
```

| API | Use |
| --- | --- |
| `putActionResult(_:for:)` | Stores a cached result for an action digest. |
| `getActionResult(_:)` | Returns a cached result, or `nil` when none exists. |
| `forgetAction(_:)` | Removes one cached action result and returns whether one existed. Referenced blobs are left intact. |
| `stats()` | Returns local cache statistics. |
| `collectGarbage(maxBytes:)` | Removes the least recently used local entries until the cache fits in `maxBytes`. Entries used within the last hour stay. |

## Build a graph

Describe a [graph](/reference/sdk#graphs-in-a-program) with the kinds and arguments you would write in
`struo.star`, and build it on this machine:

```swift
let root = URL(fileURLWithPath: "/srv/jobs/42")
var graph = StruoGraph(root: root)
graph.add("genrule", "words", ["srcs": ["words.txt"], "outs": ["sorted.txt"], "cmd": "sort $< > $@"])
graph.add("genrule", "count", ["srcs": ["./words"], "outs": ["count.txt"], "cmd": "wc -l < $< > $@"])

let targets = try await graph.build()
for path in targets["count"]!.outputs.keys {
    print(try String(contentsOf: root.appendingPathComponent(path), encoding: .utf8))
}
```

`StruoGraph(workspaceRoot:)` uses the graph the command line loads in a directory instead. Building on
the device itself works on macOS only, because iOS apps can't start other programs. `build` takes these
parameters:

| Parameter | Use |
| --- | --- |
| first, unlabeled | Names what to build, with its dependencies. By default, every target you added. A workspace needs at least one name. |
| `on` | `.workspaceProvider` uses the [execution provider](/reference/sdk#where-commands-run) the cache's infrastructure or the workspace chooses, `.infrastructure(name)` uses the infrastructure of that name, and `.provider(_:)` describes a provider. By default, commands run on this machine. |
| `cache` | Uses this `StruoCache` instead of the one the directory configures. |
| `config` | Sets build settings, such as `["os": "linux"]`, as `--config` does. |
| `memoryLimit` | Reserves this many bytes of [memory](/reference/sdk#memory-for-builds) for the build. |
| `onEvent` | Receives [progress](#follow-progress). |

`build` returns a dictionary of the requested targets by name. Each `StruoBuiltTarget` has its `kind`,
whether it was `cached`, its `actionDigest`, and its `outputs`: paths relative to the graph's
directory, with the digest `getTree` restores each from, or `nil` when that isn't known.

### Build from a file snapshot

This needs version 4.14.0 or later of the SDK.

`StruoGraph(workspaceRoot: url)` accepts a directory or its `struo.star` file. For inline source,
use `try StruoGraph(starlark: source, files: files)`. Supply modules and inputs as `StruoValue`
entries keyed by relative path. Omit `files` for a self-contained manifest.

`StruoGraph(files:)` takes workspace-relative paths instead of a directory. With a `struo.star`
entry, it loads that workspace and you name the targets to build. Without one, add targets yourself:

```swift
let cache = StruoCache()
var graph = StruoGraph(files: ["words.txt": "pear\nfig\n"])
graph.add("genrule", "words", ["srcs": ["words.txt"], "outs": ["sorted.txt"], "cmd": "sort $< > $@"])
let targets = try await graph.build(cache: cache)
for case let digest? in targets["words"]!.outputs.values {
    try await cache.getTree(digest, writeTo: URL(fileURLWithPath: "sorted.txt"))
}
```

Each entry is a `StruoValue`: UTF-8 text, `.bytes(data)` for `Data`, `["digest": .string(hex)]` for
a BLAKE3 blob in the cache, `["directory": true]` for an empty directory, or
`["base64": .string(encoded)]` with optional `"executable": true`.

Pass a cache explicitly. Struo removes its private working directory after the build, so use output
digests to restore files. Only build trusted snapshots: their commands can run on your machine.

### Follow progress

Pass a closure to receive each `StruoBuildEvent`:

```swift
try await graph.build(on: .workspaceProvider) { event in
    switch event {
    case let .targetFinished(target, _, cached, _): print("\(target) (cached: \(cached))")
    case let .log(_, text): print(text, terminator: "")
    default: break
    }
}
```

| Case | Associated values |
| --- | --- |
| `.planned` | `count` more targets are going to be built. |
| `.targetStarted` | `target` |
| `.actionFinished` | `target`, `name`, `succeeded`, `cached`, `exitCode`, `duration` |
| `.targetFinished` | `target`, `succeeded`, `cached`, `duration` |
| `.log` | `stream`, which is `.stdout` or `.stderr`, and `text`. Commands that run at the same time share one log. |
| `.dropped` | `count` events were lost because they came faster than you read them. |

Durations are in seconds. The build [stops](/reference/sdk#stop-a-build) when the closure throws, or when
you cancel the task that runs it.

## Run a command

`StruoCompute` runs one command on an execution provider and caches its result. The command receives
only the inputs you pass by digest and returns only the outputs you declare.

By default, `make` runs at the action root, so it needs both `Makefile` and `src/`
there. Configure an execution provider with Make and your compiler on the worker.
Set `workspaceURL` to the workspace root and `outputURL` to the local destination
for the binary. The `app` rule must write `out/app`.

```swift
let cache = StruoCache(workspaceRoot: workspaceURL)
let makefile = try await cache.putTree(at: workspaceURL.appendingPathComponent("Makefile"))
let source = try await cache.putTree(at: workspaceURL.appendingPathComponent("src"))

let run = try await StruoCompute().run(
    StruoAction(
        ["make", "-j8", "app"],
        env: ["PATH": "/usr/local/bin:/usr/bin:/bin"],
        inputs: ["Makefile": makefile, "src": source],
        outputs: ["out/app"],
        timeout: 600
    ),
    cache: cache
)
if run.result.exitCode == 0, let app = run.result.outputs["out/app"] {
    try await cache.getTree(app, writeTo: outputURL)
}
```

Without arguments, `StruoCompute` uses the execution provider of the cache's infrastructure or workspace.
`StruoCompute(provider: "farm")` uses another infrastructure from either, and `StruoCompute(pool:)` takes
providers in order of preference. `stateRoot` keeps cleanup records for remote sandboxes in a directory of
your choice.

| Parameter of `StruoAction` | Use |
| --- | --- |
| `env`, `cwd` | Environment variables, and the directory to run in. |
| `inputs` | A dictionary of paths to digests from `putTree(at:)`. |
| `outputs` | Files and directories the command produces. |
| `timeout` | Seconds after which the command is stopped. |
| `cpus`, `memoryBytes`, `platform` | What the command needs. See [how a command is placed](/reference/sdk#how-a-single-command-is-placed). |
| `acceptUndeclaredSize` | Also uses providers that don't say how large their machines are. |
| `cachePolicy` | `.readWrite` by default, `.writeOnly`, or `.off`. |

Cancel the task that runs a command to stop it.

## Handle errors

A graph that can't be built throws `StruoBuildFailure`. React to its
[`kind`](/reference/sdk#error-kinds):

```swift
do {
    try await graph.build(on: .workspaceProvider)
} catch let failure as StruoBuildFailure where failure.kind == .unavailable {
    try await graph.build()
}
```

It also has the `target` at fault, when Struo knows it. For a mistake in the graph, its `code`,
`attribute`, and `repairs` say what to change.

Everything else throws `StruoError`: `.api(message)` for an error Struo returned, and `.invalidUTF8`
when text can't be encoded. Cancelling a task throws `CancellationError`. A missing action result is
`nil`, not an error.

## Read next

- [SDK reference](/reference/sdk): look up cache locations, memory limits, and error kinds.
- [Graph](/guide/graph/): learn what targets are and which kinds exist.
- [Remote cache](/guide/infrastructure/): set up a shared cache or an execution provider.
