# Swift SDK

Use the Struo Swift SDK to store blobs and action results in a local or shared
Struo cache from apps and tools on Apple platforms, with async APIs.

The SDK stores and reads results. It doesn't run commands or scripts; use the
[command line](/reference/cli/) for that. See the [SDK overview](/guide/sdk/) to
compare languages.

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
            url: "https://github.com/tuist/struo/releases/download/0.1.0/Struo.xcframework.zip",
            checksum: "<checksum>"
        ),
    ]
)
```

Replace the version in the download address with the Struo release you want to
use. The checksum is published next to the release asset and can also be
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
| `init()` | Opens the [default local cache](/guide/sdk/#choose-a-cache). |
| `init(localCacheRoot:)` | Opens an isolated local cache at a caller-owned file URL. |
| `init(workspaceRoot:)` | Opens the cache the command line uses for the workspace at this file URL. |
| `version` | Returns the linked Struo version. |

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

## Errors and types

| Type | Use |
| --- | --- |
| `StruoActionResult` | Stores `exitCode`, optional `stdout` and `stderr` digests, and an `outputs` map of digests. |
| `StruoActionKey` | Builds a versioned action digest from ordered, labeled inputs. |
| `StruoCacheStats` | Reports `blobCount`, `blobBytes`, `actionCount`, and `actionBytes` for the local tier. |
| `StruoError` | Reports failures: `.api(message)` for an error returned by Struo, and `.invalidUTF8` when a request or response cannot be encoded. |

A missing action result returns `nil`. A remote service that cannot answer
throws instead of reporting a miss; see
[misses, failures, and integrity](/guide/sdk/#misses-failures-and-integrity).

## Next steps

- [SDK overview](/guide/sdk/): understand cache selection, retries, and
  transfer budgets shared by every SDK.
- [C SDK](/guide/sdk/c): use Struo from another language that can call C.
- [Infrastructure](/guide/infrastructure/): configure the remote cache that a
  workspace-bound client resolves.
