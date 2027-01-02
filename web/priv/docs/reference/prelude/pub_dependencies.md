# `pub_dependencies`

The [pub workspace](/reference/prelude/pub_workspace) creates one dependency
target for its lockfile. `struo build pub.dependencies` fetches the public
pub.dev archives and checks their hashes without compiling a program.

The `pub_dependencies` provider supplies `pub_cache`, `pub_inputs` and
`pub_lock` for offline verification. Its `dart_sdk` field holds the
pinned SDK version, or an empty string when none is pinned. When `pub_lock` is present, the consumer
writes this lockfile into its private copy. Otherwise it uses `pubspec.lock`.
Run `struo lock` to reconcile pins under `struo.lock/pub/` with the manifests.
Struo rejects missing hashes and changes to a pinned version's checksum.

## Read next

- [Dart](/guide/graph/dart): lock and build a package.
- [`pub_workspace`](/reference/prelude/pub_workspace): the target that creates this one.
