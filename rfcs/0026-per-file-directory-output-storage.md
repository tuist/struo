# Store directory outputs file by file

Status: proposed

A directory output should be stored as a tree of content-addressed files, so an action that changes one file in a large directory stores and transfers that file, not the whole directory again. What a directory output is, and every digest that enters an action key, stays the same.

## Motivation

Today a directory output becomes one cache blob that holds every file in it. Two outputs that differ in one byte share nothing in the cache.

Instruction-mode Dockerfile builds show the cost most clearly, because every instruction declares the whole image layout as its output. Building a four-instruction Dockerfile on `python:3.12-slim`, where each layout is 42 MB, then editing one copied file, adds 206 MB to the local cache. The three changed instruction snapshots and the export layout each store another full copy of the base layers, and the archive stores one more. The new layer itself is a few kilobytes. A remote cache uploads the same 206 MB.

BuildKit has the same problem one level down, and other builders gain from fixing it. Its native snapshotter copies the parent filesystem at every layer, while an overlay snapshotter stores only the changed layer: one published comparison measured 83% less disk and cold builds 2.16 times faster. bpack, an experimental Dockerfile builder, keeps verified OCI blobs and reuses them across builds rather than writing them again.

The problem is not specific to containers. Any action whose output is a large directory that mostly repeats an input, such as an application bundle, a generated SDK, or a vendored dependency tree, pays the same price.

## Scope

This changes how the cache stores directory outputs, not what an action declares or how its key is computed. It stays toolchain-neutral: the cache knows files, modes, symbolic links and digests, never image layouts or bundles. Target kinds need no change to benefit.

Directory inputs and input digests are out of scope. A directory input keeps its current digest, so no action key changes and existing results stay valid.

## Storage

Capture walks the directory as it does now, in sorted path order, and produces a tree manifest: one entry per file or symbolic link, with its relative path, kind, mode, size and the digest of its content. Each file's content is stored as its own blob, after checking whether the cache already holds it, the way file outputs are reused today. The manifest is stored as a blob too, and the action result points the output at it.

The manifest also records the digest the whole directory has today. That keeps the existing check exact that skips restoring a directory already on disk with the cached content, and keeps anything that compares a directory output with that directory's input digest correct.

Small files make a tree with many tiny blobs expensive to store and transfer. Files under a threshold are inlined in the manifest, as the remote execution protocol does for small blobs.

Capture keeps today's resource rules. It streams each file through bounded buffers, writes the manifest incrementally rather than holding it in memory, and stores files in parallel only under the action's admission.

## Restore

Restore reads the manifest, then fetches only the children the local cache lacks, in parallel and within the existing restore concurrency and memory limits. A file already in the destination with the expected content is left alone. Restore stays atomic per output: the tree is staged next to its destination and published by rename, as directory outputs are now.

Restore accepts the existing single-blob encoding indefinitely, so caches written by older versions keep working and no migration is needed. Only new captures use the tree form.

## Garbage collection and remote caches

Collection now protects the blobs an action result names. With trees, it must also protect every child of a manifest the result names. Collection recognises a manifest by its header and follows its children; a corrupt manifest protects nothing, matching how a corrupt action result is handled.

A remote cache stores manifests and children as ordinary blobs. Upload skips children the remote already holds, so an edit sends only changed files and the new manifest. The remote execution protocol already models directories as trees, so a later change can map this manifest to that protocol's tree message without changing the local format.

## Duplication on disk

Per-file storage removes the duplication in the cache, but each materialized output is still a full directory on disk: the five Dockerfile layouts above still take 248 MB in the workspace. Two ways to share the bytes:

- Clone each file from the cache where the filesystem supports copy-on-write clones (APFS, Btrfs, XFS). Outputs stay writable and never alias the cache, but most Linux filesystems, including ext4, fall back to a full copy.
- Hard link files of outputs declared read-only to their cache blobs. This shares bytes on every filesystem, but a tool that writes into such an output would corrupt the cache, so it needs an explicit read-only declaration and verification on reuse.

## Open questions

1. Should the inline threshold be fixed, or follow the cache provider's own small-blob limit?
2. Should the manifest record each file's modification time? Today's directory blob does not, and Dockerfile snapshots depend on layer timestamps that the export step rewrites, so adding it changes nothing they rely on, but other target kinds may care.
3. Is a read-only output declaration worth adding for hard-link materialization, or are copy-on-write clones enough?

## Release gates

1. Capture the same directory with the old and new encodings and verify that both restore to identical trees: contents, modes, symbolic links and empty-directory rules, including atomic directory outputs.
2. Verify that no action key changes: build a graph before and after the change and compare every action digest.
3. Rebuild the four-instruction Dockerfile above with a one-file edit. Measure cache growth per edit, now 206 MB, and edit and no-op wall time, now 1.31 s and 0.15 s, over paired release runs. Growth should be close to the changed layer, and wall time must not regress.
4. Restore a cache written by the previous release, and run collection on a cache that mixes both encodings, verifying that it removes no child of a surviving manifest.
5. Capture and restore a directory with 100,000 small files within the default memory budget, and measure them against the current encoding.
