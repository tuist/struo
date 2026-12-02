# Reuse native graphs when source observations stay the same

Status: proposed

A native resolver should invalidate its graph when the answers it derives from source text change, not whenever the source bytes change. Compiler actions still depend on the full source bytes.

## Motivation

With Struo 2.56.3 and Xcode 27.2 (27B52), build an Xcode project with two Swift frameworks, `Consumer` and `Shared`. Give `Consumer` one source file containing `import Shared` and a function that returns `1`. A second `struo build Consumer` reuses the recorded graph. Changing only `return 1` to `return 2` replaces the recorded graph and invalidates the build result. The edit should invalidate compilation of `Consumer` without rediscovering the graph when the native resolver still sees the same imports.

## Scope

This extends native graph observation validation, not source compilation or the [typed graph model](0001-build-graph.md). Keep language-specific interpretation in the Starlark target kind. A resolver that really consumes all the bytes continues to record a full-content read. Deferred package analysis and action-level test discovery also read source but have different lifetimes; keep their existing inputs until their own invalidation rules are covered.

## Observation and validation

Represent a source read by the answer the resolver actually uses. Where it preserves current matching semantics, use the existing file-contains observation for literal markers such as `import XCTest`, `import Testing` and the SwiftPM snippet `@main` check. For inferred dependencies, add a generic deterministic file projection that can run the same pure Starlark scanner at validation time.

Record the scanner identity and options, the file digest, and its exact ordered result, including visibility information when the scanner returns it. Reuse an unchanged digest without rescanning. When bytes differ, run the scanner against the same snapshot used for the digest and invalidate only if the answer changes. The projector may read only its supplied input and cannot write files or launch commands. If its identity changes, the file is unreadable, or the result cannot be validated, derive the graph again. Use watcher coverage to narrow checks where available; do not assume files are unchanged when it is unavailable.

## Open question

Is a generic pure Starlark file projection the right validation boundary? Typed marker observations cover the boolean checks, but they cannot preserve the order or the visibility of imports. A toolchain-specific parser in Rust would duplicate the scanner's rules and would also tie generic cache validation to Swift.

## Release gates

1. Verify that a no-op reuses the graph. Modify only a function body and verify that the build still recompiles the edited target without deriving a new graph.
2. Add, remove, reorder and change the visibility of imports, including re-exports. Verify each graph-dependent answer, including test reachability and dependency surfaces.
3. Change the test and snippet markers, add and remove sources, edit a manifest, and exercise an unavailable watcher or projector. Compare reuse with fresh resolution, including conservative invalidation where the previous result cannot be validated.
4. Measure unchanged validation and edited-file validation separately so that the added check does not slow the no-op case.
