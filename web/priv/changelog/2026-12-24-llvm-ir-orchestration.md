---
title: Incremental LLVM IR partitioning and distributed ThinLTO
date: 2026-12-24
---

[`llvm_binary`](/reference/prelude/llvm_binary) links polyglot C, C++, Zig, and
Rust executables through content-addressed LLVM IR partitioning and distributed
ThinLTO. Opt in on [`c_library`](/reference/prelude/c_library),
[`zig_static_library`](/reference/prelude/zig_static_library),
[`zig_binary`](/reference/prelude/zig_binary),
[`zig_shared_library`](/reference/prelude/zig_shared_library), and
[`rust_library`](/reference/prelude/rust_library) targets with
`llvm_ir_mode = "thin_lto"` and `llvm_ir_partitions` to split raw LLVM IR into
deterministic, content-stable shards before `-O3` optimization.

After a small edit, only modified shards re-run pre-link optimization, and
ThinLTO backend actions depend only on their own bitcode, summary index, and
exact imported units so untouched shards hit the local or remote cache.
