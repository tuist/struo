# Store directory outputs as content-defined chunks

Status: implemented for the local cache

The local cache stores a directory output as a list of content-defined chunks. An action that changes one file in a large directory then stores the chunks around that file, not the whole directory again. The digest of a directory output, and every digest that enters an action key, stay the same.

## Motivation

Before this change, a directory output became one cache blob that held every file in it. Two outputs that differed in one byte shared nothing in the cache.

Instruction-mode Dockerfile builds show the cost most clearly, because every instruction declares the whole image layout as its output. Take a four-instruction Dockerfile on `python:3.12-slim`, where each layout is 42 MB. Editing one copied file added about 206 MB to the local cache, though the new layer is a few kilobytes. The three changed instruction snapshots and the export layout each stored another full copy of the base layers.

BuildKit has the same problem one level down, and other builders gain from fixing it. Its native snapshotter copies the parent filesystem at every layer, while an overlay snapshotter stores only the changed layer: one published comparison measured 83% less disk and cold builds 2.16 times faster. bpack, an experimental Dockerfile builder, keeps verified OCI blobs and reuses them across builds rather than writing them again.

The problem is not specific to containers. Any action whose output is a large directory that mostly repeats an input, such as an application bundle, a generated SDK, or a vendored dependency tree, paid the same price.

## Scope

This changes how the local cache stores directory outputs, not what an action declares or how its key is computed. It stays toolchain-neutral: the cache cuts bytes where their content says to and never knows about image layouts or bundles. Target kinds need no change to benefit.

Large file outputs keep their current storage, because chunking runs on one thread and would give up the parallel compression they use today.

## Storage

Capture writes the directory's existing serialized form, unchanged, through a chunk writer. A gear rolling hash cuts the stream between 256 KiB and 4 MiB, about every mebibyte on average. Because cuts depend on content, not offsets, an inserted or removed file shifts the following bytes without changing their chunks.

Each chunk is an ordinary compressed blob addressed by its own digest, and a chunk the cache already holds is not written again. The output's digest is still the digest of its whole serialized content. The blob file under that digest holds a chunk list instead of the bytes: a compressed-blob header with the total size, a zstd skippable frame tagged `struo.chunks.v1`, and each chunk's digest and length. The compressor never writes skippable frames, so no other stored blob starts this way. An output that fits one chunk is stored as that chunk, exactly as before.

Capture keeps today's resource rules: the writer holds at most one 4 MiB chunk in memory and runs under the action's admission.

## Restore and integrity

Every reader of the local store recognizes a chunk list and reads the chunks in order: whole-blob reads, bounded reads, streaming restore, copies to a file, and staged restore. Each chunk is checked against its digest as it is read. A chunk that fails is removed, so a later capture writes it again instead of reusing it, and the read fails as corrupt, the same as for any other blob.

Blobs stored before this change are read as before, so no migration is needed.

## Garbage collection and remote caches

Collection counts every chunk a surviving action's chunk list names as a reference of that action, so chunks live and go with the results that use them.

Remote caches are unchanged. Uploads read the blob through the same readers and send the whole content, so a remote cache and older clients see ordinary blobs. Sending only missing chunks to a remote is possible later but needs a remote format change.

## Results

Measured over six paired release runs of the four-instruction Dockerfile above, each run editing the copied file and then building again with no change:

| | Before | After |
| --- | --- | --- |
| Cache size after the first build | 249 MB | 93 MB |
| Cache growth per edit | about 206 MB | about 50 MB |
| Median edit build | 1,445 ms | 1,320 ms |
| Median no-op build | 164 ms | 130 ms |

Every pair produced the same image manifest. The "After" timings also include remembering the Buildx version between analyses, so this change alone at least does not slow builds down. Most of the remaining growth is the exported image archive, a single 43 MB file. Chunking large files too brought growth down to about 12 MB per edit in an earlier run, at the cost of their parallel compression; that is left for when the chunk writer can compress in parallel.

## Duplication on disk

Chunked storage removes the duplication in the cache, but each materialized output was still a full directory on disk: the five Dockerfile layouts above took 248 MB in the workspace.

An action can now declare `read_only_outputs = True`, a promise that nothing writes into its outputs once it finishes. After a target's outputs are on disk, whether restored or just produced, Struo hard links identical files of 64 KiB or more among its read-only outputs to one copy kept under `.struo/shared`. A file joins an existing copy only when its mode matches and its bytes compare equal, so a copy that something damaged is replaced rather than spread. Copies no output links to any more are removed. The links never point into the cache, so a tool that broke the promise could change other outputs on disk but never a cached result. The declaration does not enter the action key.

The Dockerfile instruction snapshots and export declare their outputs read-only, because BuildKit replaces each layout as a whole and later steps only read it. Over the same six paired runs the workspace holds about 84 MB instead of 249 MB, with unchanged build times and identical manifests.

Copy-on-write clones would share bytes without the promise, but most Linux filesystems, including ext4, do not support them.

## Remaining work

Uploading only missing chunks to remote caches is the open item.
