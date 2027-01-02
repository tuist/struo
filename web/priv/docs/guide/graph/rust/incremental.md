# Rust incremental compilation

When you edit a crate you have built before, Struo lets the compiler reuse its own
work from the last build, as Cargo does. You don't have to turn it on. Struo first
looks for a result your team or CI already built, and compiles only when there is
none.

The first build of a crate compiles in full and shares the result. When it ends, Struo
on Linux compiles your crates once more in the background, so the compiler has its earlier
work ready for your first edit. Edits then compile only what they affect.

The background run has the lowest priority and pauses while other programs need the
processor, such as a build in another checkout. It stops when you build the same checkout
again, and works for ten minutes at most. Checkouts that share a local cache take turns.
If you edit a crate before Struo finishes it, that edit compiles in full. To turn the
background run off, set the `STRUO_WARM_UP` environment variable to `0`.

On macOS the background run is off, because it can't pause there and can slow builds in
other checkouts. Set `STRUO_WARM_UP` to `1` to turn it on.

What the compiler builds from its earlier work can differ from a full compile in its
bytes, so those results, and what is built from them, stay on your computer. CI, builds
with `--remote` and builds in a sandbox always compile in full and share what they
build.

This applies to development builds of your own libraries and programs, on Linux and
macOS. It doesn't apply to release builds, tests, or dependencies. Struo compiles in
full when your compiler flags set `-C incremental` or when another build of the same
workspace is using the compiler's earlier work.

If you save a source while it compiles, the build finishes, but Struo doesn't cache
that crate, because the result could mix both versions. The next build compiles it
again.

The files are in `.struo/` and take up to about 10 GiB in each workspace. Struo
removes the ones you used longest ago first, and compiles in full if the disk is
nearly full. To turn this off, add this to `struo.star`:

```starlark
local_execution_state(enabled = False)
```

To choose another size, set `enabled = True` and `max_size` together. With `max_size`
alone, the setting is off. The
[manifest reference](/reference/manifest#local-execution-state) explains what else
changes.

## Choose a codegen backend

This is experimental. [Forge](https://forge.prismsdk.dev/) can replace LLVM in
development builds. Install Forge with a backend for your exact Rust version, then
add it to the `cargo` target:

```starlark
codegen_backend = "forge",
codegen_backend_overrides = {"unsupported_package": "llvm"},
```

`codegen_backend` also accepts the path of another backend. Use
`codegen_backend_overrides` for crates the backend can't compile, because Struo
doesn't retry them with LLVM. Build scripts and procedural macros always use LLVM.

Struo looks for Forge in `~/.forge`, `FORGE_HOME`, or `FORGE_BACKEND`. For one
large crate, `FORGE_CODEGEN_THREADS=4 struo build <target>` can help, and can slow
down everything else that compiles at the same time.

These builds run only on your computer, without coverage or link-time
optimization. Keep LLVM for releases and debugging until you have tested your
project with Forge.

## Read next

- [Incremental builds](/guide/local-execution/incremental-builds): see which steps run again after an edit.
- [Rust](/guide/graph/rust#build-with-the-release-profile): build with the release profile.
