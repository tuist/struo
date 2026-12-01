---
title: Ready Zig packages no longer wait for unrelated downloads
date: 2026-11-30
---

Struo makes complete Zig package closures available while unrelated sources in the same dependency set are still downloading. Packages with lazy dependencies retain shared discovery so their import mappings stay correct. Consumers of an aggregate dependency set still wait for all selected packages.

Custom target kinds can opt into partial producer snapshots with `defer_graph(after_any = True)`. Discovery permits up to 1,024 full snapshots plus 1,024 partial snapshots per session, replacing the previous shared 1,024-request limit. After the partial allowance is exhausted, requests wait for all their producers. Normal resource admission still applies to every callback.

Retained continuation arguments and newly selected metadata share a 64 MiB per-request budget. This prevents a single continuation chain from bypassing its input limit by retaining earlier metadata. It does not bound aggregate session state or arbitrary callback allocations.
