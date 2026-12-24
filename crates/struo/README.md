# struo

Libraries for using Struo from your own program.

## Rust

Add the crate from this repository:

```toml
[dependencies]
struo = { git = "https://github.com/tuist/struo" }
```

Read and write blobs with a local cache:

```rust
#[tokio::main]
async fn main() -> struo::Result<()> {
    let cache = struo::Cache::new();
    let digest = cache.put_blob(b"hello").await?;
    let bytes = cache.get_blob(digest).await?;

    assert_eq!(bytes, b"hello");
    Ok(())
}
```

The high-level programming interface is:

- `Cache`: reusable client bound to the default local cache described by the
  [freedesktop.org base directory specification](https://specifications.freedesktop.org/basedir-spec/latest/).
- Cache selection: `local` for an isolated root and `from_workspace` for the
  same effective provider as the command line. `CacheOptions` also takes an
  `Infrastructure` with providers and credentials to use at run time.
- Blob operations: in-memory access with `put_blob` and `get_blob`, bounded
  input with `put_stream` and `put_file`, file output with
  `get_blob_to_file`, and existence checks with `has_blob`.
- Action-cache operations: `put_action_result`, `get_action_result`, and `forget_action`.
- Action identity: `ActionKeyBuilder` builds a versioned digest from ordered,
  labeled inputs.
- Work: `Graph` builds targets and what they depend on, and `Compute` runs one
  command, on this machine or on a remote execution provider.
- Cache primitives: `Digest`, `ActionResult`, `Stats`, `CacheProvider`,
  `TuistCacheConfig`, and `digest_from_hex`.

## Apple

Reference `Struo.xcframework.zip` from a release with a Swift Package Manager
binary target named `Struo`. Then vendor the `Struo.swift` wrapper from the
matching release tag into the Swift target that depends on that binary target:

```swift
let struo = StruoCache()
let digest = try await struo.putBlob(Data("hello".utf8))
let bytes = try await struo.getBlob(digest)

print(String(decoding: bytes, as: UTF8.self))
```

If you call the C application programming interface directly, all owned
strings returned by `struo_*` functions must be released with
`struo_string_free`. The C module name is `Struo`.
[JavaScript Object Notation](https://www.json.org/json-en.html) requests omit
cache-selection fields for the default local cache, or provide
`local_cache_root` or `workspace_root`. `infrastructure` passes providers and
their credentials at run time. File operations keep large payloads
out of the host language's memory.

## Ruby

Install the Ruby library from RubyGems:

```sh
gem install struo
```

Use it to read and write blobs through the default local cache:

```ruby
require "struo"

cache = Struo::Cache.new
digest = cache.put_blob("hello")
bytes = cache.get_blob(digest)

puts bytes
```

## JavaScript

Install the JavaScript library from npm:

```sh
npm install @tuist/struo
```

Use it from Node.js:

```js
import { Cache } from "@tuist/struo";

const cache = new Cache();
const digest = await cache.putBlob("hello");
const bytes = await cache.getBlob(digest);

console.log(bytes.toString());
```

## Elixir

Add the package to `mix.exs`. It downloads a prebuilt library, so you don't need
Rust:

```elixir
{:struo, "~> 4.5"}
```

Use it to read and write blobs through the default local cache:

```elixir
{:ok, cache} = Struo.Cache.open()
{:ok, digest} = Struo.Cache.put_blob(cache, "hello")
{:ok, "hello"} = Struo.Cache.get_blob(cache, digest)
```

## C responses

Foreign functions return
[Unicode Transformation Format, 8-bit (UTF-8)](https://www.unicode.org/faq/utf_bom.html#UTF8)
[JavaScript Object Notation](https://www.json.org/json-en.html):

```json
{ "status": "ok", "value": "..." }
```

or:

```json
{ "status": "error", "kind": "not_found", "message": "..." }
```

`struo_cache_get_blob_json` returns this value on success:

```json
{
  "bytes": [104, 101, 108, 108, 111]
}
```

## Building locally

On macOS with Xcode installed:

```sh
mise run release:package-xcframework --version 0.0.0
```

The task writes `dist/Struo.xcframework.zip` and a
[Secure Hash Algorithm 256-bit](https://csrc.nist.gov/pubs/fips/180-4/upd1/final)
checksum file.
