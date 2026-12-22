# Struo SDKs

Use Struo's cache from your own program. If your tool does slow work, it can save the
result, and any computer that shares the cache can restore it instead of doing the work
again.

To cache a command or script you already have, you don't need an SDK. Add a few
[header comments](/guide/scripted/) or use the [command line](/reference/cli/).

## Choose a language

| Language | Package | Call style | Guide |
| --- | --- | --- | --- |
| Rust | `struo` crate | Asynchronous | [Rust SDK](/guide/sdk/rust) |
| Swift | `Struo.xcframework` and the matching Swift wrapper | Asynchronous | [Swift SDK](/guide/sdk/swift) |
| Ruby | `struo` gem | Synchronous | [Ruby SDK](/guide/sdk/ruby) |
| JavaScript | `@tuist/struo` package for Node.js and browsers | Promise-based | [JavaScript SDK](/guide/sdk/javascript) |
| C | `libstruo` and `struo.h` | Synchronous | [C SDK](/guide/sdk/c) |

Results are compatible between languages, so a Ruby tool can read what a Rust tool saved.

## What every SDK provides

- Store bytes or files, called blobs, and read them back by digest. A digest is a
  fingerprint of the content.
- Build an action key, which identifies one piece of work, or
  [action](/guide/concepts#action), by its inputs.
- Save the result of that work under its key, look it up later, or remove it.
- Read how much the local cache holds.

An SDK doesn't do the work for you: your program looks up the key, does the work on a miss,
and saves the result. The Rust, C, and Node.js SDKs can also
[run a command on a remote worker](/guide/sdk/rust#run-actions-remotely). Browsers can do so
through a [Remote Execution API service](/guide/sdk/javascript#remote-execution-in-the-browser),
or run work in [other tabs and GitLab pipelines](/guide/sdk/javascript#browser-execution).

## Choose a cache

Each SDK outside the browser can open three caches:

- **Default local cache:** the one the `struo` command uses on this computer. It is in
  `$XDG_CACHE_HOME/struo/cas`, or `$HOME/.cache/struo/cas` when that variable isn't set.
- **Local cache in a directory you choose:** useful in tests, or when your program should
  delete the cache itself.
- **Workspace cache:** the same cache the command line uses in a project, including its
  [shared cache](/guide/infrastructure/). The `STRUO_CACHE_PROVIDER` variable comes first, then
  the project's configuration, then your user configuration.

A browser has its own cache and can't read a project's configuration. See
[Browser cache](/guide/sdk/javascript#browser-cache).

With a shared cache, Struo always writes locally first. If the upload fails, the local result
stays usable. Data you store as a stream stays on this computer when it is larger than 8 MiB.
Statistics cover the local cache only.

## Design action keys

An action key must include everything that can change the result: input files, options, and the
version of the tool. If you forget one, Struo can return a wrong result, and the SDK can't
notice.

Start the key with a namespace of your own, such as `example.compile`, so tools don't collide.
Add the inputs in the same order every time.

If you aren't sure what affects a result, store only blobs at first and add action results
later.

## Misses, failures, and integrity

A miss means the cache is sure that it doesn't have the result. Do the work and save it.

An error means Struo couldn't find out, for example because the shared cache is down, the
credentials are wrong, or an entry is damaged. To keep working during an outage, catch the error
and do the work without the cache. Don't treat an error as a miss, because it can hide a wrong
setup.

Struo retries short outages itself, up to a time limit. It never retries wrong credentials or
invalid requests; sign in again to fix the first.

Struo checks blobs against their digest before you get them. It removes a damaged local copy and
downloads it once more when there is a shared cache. Otherwise the read fails and reports the
blob as corrupt.

Reading a blob returns all of it in memory. Copy large ones to a file instead. Error messages leave
out what a server sent back, because it can contain credentials.

## Transfer budgets

Uploads and downloads use at most 256 MiB of memory and 32 GiB of temporary disk space by default.
Each open cache has its own budget, and copies of one Rust client share theirs.

A download needs a little more than twice its size in temporary disk space. Uploading data that is
already in memory needs about twice its size again. Work that doesn't fit fails with an error
before anything is sent. Use the file methods for large data to avoid this.

If you set a lower memory budget in Rust, allow at least 32 MiB and 64 KiB, and more for uploads
from memory above roughly 15 MiB. The budget doesn't cover everything the process uses, such as
connections and compression.

## Next steps

- [Rust SDK](/guide/sdk/rust): start here for Rust, or to run commands remotely.
- [JavaScript SDK](/guide/sdk/javascript): use the cache in Node.js or a browser.
- [Infrastructure](/guide/infrastructure/): set up the shared cache that a workspace client uses.
