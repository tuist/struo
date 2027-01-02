# SDK reference

These rules apply to every [Struo SDK](/guide/sdk/). To install one and see its functions, read the
page for your language.

## Choose a cache

Each SDK outside the browser can open three caches:

- **Default local cache:** the one the `struo` command uses on this computer. It is in
  `$XDG_CACHE_HOME/struo/cas`, or `$HOME/.cache/struo/cas` when that variable isn't set.
- **Local cache in a directory you choose:** useful in tests, or when your program should
  delete the cache itself.
- **Workspace cache:** the same cache the command line uses in a project, including its
  [shared cache](/guide/infrastructure/). The `STRUO_CACHE_PROVIDER` variable comes first, then
  the project's configuration, then your user configuration.

Your program can also [choose the shared cache itself](#infrastructure-at-run-time), alone or on top of
a workspace.

A browser has its own cache and can't read a project's configuration. See
[Browser cache](/guide/sdk/javascript/browser#browser-cache).

With a shared cache, Struo always writes locally first. If the upload fails, the local result
stays usable. Data you store as a stream stays on this computer when it is larger than 8 MiB.
Statistics cover the local cache only.

## Graphs in a program

A [graph](/guide/graph/) is a set of targets and what each depends on. Every SDK outside the
browser can build these two kinds. [Browser builds](/guide/sdk/javascript/browser#build-a-graph-in-the-browser)
support a few target kinds and need a remote service:

- **A graph you describe in your program.** Each target takes the kind and arguments you would write
  in `struo.star`, such as [`genrule`](/reference/prelude/genrule).
- **The graph of a workspace.** Struo loads it from a directory as the command line does. Name what to
  build, because a workspace can hold thousands of targets.

On disk, targets read files below the root directory and write outputs to `.struo/out` in it.
The part of a target's name before its last `/` is the directory its files are relative to. Refer to
a target of the same directory as `./name`, and to one elsewhere as `directory/name`.

If the root directory of a graph you describe holds a `struo.star`, its infrastructure, settings, and
target kinds apply, but its targets don't.

A native target has the same cache key wherever you declare it. A service reuses what the command line built,
and the other way around, when both use the same cache.

### File snapshots

This needs an SDK released after Struo 4.13.1.

Supply a complete map of relative paths instead of a checkout. Use `/` between components. Leave
out `.` and `..`, absolute paths, `.struo`, symlinks and paths below a file. Parent directories
are implicit. Include `struo.star` and name what to build, or omit it and add targets in code.
To rename a file, pass a new snapshot with the new path and omit the old one. Reuse the cache.

You can also pass the root Starlark source separately. Supply `struo.star` only once. The SDK
resolves `load()` before it schedules any actions. For example, this root loads a named module:

```starlark
load("rules/list.star", "declare")
declare()
```

Supply `rules/list.star` in the file map. Inside that module, `load("./opts.star", "ext")`
reads `rules/opts.star`. Both `load("../opts.star", "ext")` and `load("opts.star", "ext")`
read `opts.star` at the workspace root. Imports cannot leave the workspace. Use the same paths
on disk when you pass a workspace directory or its `struo.star` path instead.

Native SDKs accept UTF-8 strings, `{ "base64": "..." }` with optional `"executable": true` on Unix,
`{ "directory": true }`, and `{ "digest": "..." }` for a BLAKE3 blob already in the cache. Keep
inline contents within 64 MiB. Struo stages all entries in a fresh temporary directory and checks
blob contents against their digests. The directory disappears after the build. Restore each output
with a non-null tree digest from the same cache. Only build trusted inputs: a private directory
doesn't isolate commands from the rest of the machine.

[Browser builds](/guide/sdk/javascript/browser#build-a-graph-in-the-browser) keep files in memory, run a
subset of the rules and use the executor's SHA-256 file references. These aren't native cache keys.

### Stop a build

Every SDK that supports graph builds can stop them. Struo kills commands on your machine.
A provider starts no further commands for the build, but may finish the ones it is already running.

### Memory for builds

Builds in one process share a memory budget of two thirds of the machine's memory. Each reserves its
part before it starts, and waits until that part is free:

- **On this machine,** a build reserves the whole budget, so builds run one after another.
- **On a provider,** it reserves a quarter of the budget, and at least 1 GiB, so several can run side
  by side.

Set the build's memory limit to change this, to 512 MiB or more. A lower limit lets more builds run at
once, and each then runs fewer commands at the same time. A limit above the budget reserves all of it.

### Pinned toolchains

An action that [requires a recorded toolchain](/reference/modules/toolchains#declare-a-toolchain-family) runs
under `struo-toolchain-guard`, a program that checks the installation. The command line includes it,
and the SDK packages don't. Without it, such an action fails with `toolchain_guard_unavailable`.

Take the program from the archive of the same
[Struo release](https://github.com/tuist/struo/releases), and set these variables to absolute paths
before your program starts:

- `STRUO_TOOLCHAIN_GUARD` names the guard for the machine your program runs on.
- `STRUO_WORKER_TOOLCHAIN_GUARD` names the Apple silicon guard. Actions that run in a macOS sandbox
  need it.

## Where commands run

A graph builds on the machine your program runs on unless you ask for an execution provider. A single
command always runs on a provider.

You can use the provider the workspace or your program chooses, name another one that either declares,
or describe a sandbox provider for one build or command. Your user configuration applies when nothing
else chooses one. Struo doesn't pick one for you: without any of these, it fails and says what to add.

To choose the provider for everyone who works on a project, declare it in the `struo.star` of the graph's
or the cache's directory. This one uses a
[Remote Execution API service](/guide/infrastructure/reapi) for commands and for the cache:

```starlark
infrastructure(
    name = "farm",
    kind = "reapi",
    url = "grpcs://build.example.com",
    platform = {"OSFamily": "linux"},
)

use_infrastructure(
    cache = {"provider": "farm"},
    execution = {"provider": "farm"},
)
```

### Infrastructure at run time

A program can pass the same configuration while it runs. A service that works for several customers can
then give each one its own server and token. Pass it when you open a cache. Builds and commands that use
that cache find its providers too.

| Field | Use |
| --- | --- |
| `providers` | Declares providers by name, with the arguments of [`infrastructure`](/reference/manifest#infrastructure), such as `kind` and `url`. |
| `cache` | Chooses the shared cache: a provider's name, or `local` for none. |
| `execution` | Chooses where commands run, by a provider's name. |
| `credentials` | Gives values for the environment variables that providers read, such as the one `token_env` names. |

To set more than a name, give `cache` and `execution` the fields they take in `use_infrastructure`, such
as `{"provider": "farm"}`.

What your program passes comes before `STRUO_CACHE_PROVIDER`, the workspace, and your user configuration.
A provider replaces the declared one of the same name completely, so repeat the arguments you want to
keep. Anything you leave out still comes from the workspace.

Credentials apply to that cache only, so two caches in one process can use different tokens for the same
provider. Struo doesn't change your process's environment, and leaves credentials out of error
messages. When the shared cache your program chose has no credentials, opening or first using the cache
fails as `unauthenticated`. When a workspace chose it, Struo caches locally instead, as the command line
does.

### How a single command is placed

For a single command you can also pass a list of providers, called a pool, in order of preference.
Struo returns a cached result when there is one whose files are all still stored. Otherwise it sends
the command to the first provider that fits the CPUs, memory, timeout, and platform you ask for. When
none fits, the error gives each provider's reason.

Some providers don't say how large their machines are. A command that asks for more than one CPU, or
for a set amount of memory, skips those unless you accept undeclared sizes.

Write platforms as `linux/aarch64`, `linux/x86_64`, or `macos/aarch64`. A command that names a platform
runs only on providers that declare it, and its result is cached apart from the same command without
one. Results are also cached per provider. Infrastructure that sets `worker_pool` runs graphs, not
single commands.

The command sees only the inputs and environment variables you pass, and returns only the outputs you
declare. Its cache policy decides whether it runs again:

| Policy | Use |
| --- | --- |
| Read and write | Returns a cached result, or runs the command and stores a successful one. This is the default. |
| Write only | Always runs, and stores a successful result. |
| Off | Always runs and stores no result, for commands that aren't reproducible. |

A command that exits with a nonzero status isn't an error here, so check its exit code. In a graph, it
fails the build.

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
invalid requests.

Struo checks blobs against their digest before you get them. It removes a damaged local copy and
downloads it once more when there is a shared cache. Otherwise the read fails and reports the
blob as corrupt.

Reading a blob returns all of it in memory. Copy large ones to a file instead. Error messages leave
out what a server sent back, because it can contain credentials.

### Error kinds

An error has a kind for your program to react to, and a message for people. The names are the same in
every language, in its own spelling, such as `:not_found` in Ruby and `"notFound"` in JavaScript:

| Kind | Meaning | What to do |
| --- | --- | --- |
| `not_found` | The content isn't in the cache. | Do the work and save it. |
| `unavailable` | The cache or the provider didn't answer. | Try again later, or work without it. |
| `refused`, `unauthenticated` | Credentials were rejected or are missing. | Sign in again, or fix the token. |
| `misconfigured` | The workspace or the choice of provider is wrong. | Fix `struo.star` or your options. |
| `invalid_graph` | The graph, or the choice of what to build, is wrong. | Fix what the error's code, target, attribute, and repairs say. |
| `build_failed` | A target of a valid graph didn't build. | Read the message, which holds the command's output. |
| `unplaceable` | No provider in the pool can run the command. | Ask for less, or add a provider. |
| `execution` | Struo couldn't start, run, or capture the command. | Read the message. |

Mistakes in a call are `invalid_argument`, `invalid_digest`, or `invalid_path`. The rest are rare:
`corrupt`, `protocol`, `exhausted`, `io`, `internal`, and `other`. Later versions can add kinds, so
handle the ones you don't know. Rust has types instead of names, and Swift has kinds only for graphs.
Each [SDK page](/guide/sdk/) shows how to read them.

## Transfer budgets

Uploads and downloads use at most 256 MiB of memory and 32 GiB of temporary disk space by default.
Each open cache has its own budget, and copies of one Rust client share theirs.

A download needs a little more than twice its size in temporary disk space. Uploading data that is
already in memory needs about twice its size again. Work that doesn't fit fails with an error
before anything is sent. Use the file methods for large data to avoid this.

If you set a lower memory budget in Rust, allow at least 32 MiB and 64 KiB, and more for uploads
from memory above roughly 15 MiB. The budget doesn't cover everything the process uses, such as
connections and compression.

## What to do on the command line

Some work belongs to a person or a CI job, so the SDKs leave it to the
[command line](/reference/cli/):

| Task | Why |
| --- | --- |
| Run tests and start apps | Their reports, test selection, and terminal output are made for people and CI. |
| Run annotated scripts | The script already says how to run itself. From a program, run its command directly. |
| Pin dependencies with `struo lock` | It changes files that you review and commit. |
| Sign in and connect a project | Signing in needs a person. The SDKs use the credentials the command line saved, and the environment variables that CI sets. |
| Install and inspect toolchains | They belong to setting up a machine. |
| Build a Cargo workspace that declares a `toolchain` | Struo mounts that toolchain for its whole process, which it can't do inside your program. |
