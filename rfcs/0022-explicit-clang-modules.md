# Explicit Clang modules for Xcode targets

Status: proposed

Turn Clang module discovery and precompilation into declared actions for Objective-C sources in Xcode targets. Compile each translation unit with the precompiled modules (PCMs) it needs rather than leaving module lookup, validation and production to each compiler process.

## Motivation

Struo currently compiles these sources with implicit Clang modules. A shared implicit cache can avoid rebuilding the same PCM for every translation unit, but each compiler process still discovers and validates modules. Xcode scans each compiler invocation, builds one PCM per module and compatible context, then compiles with `-fno-implicit-modules` and explicit `-fmodule-file=` operands.

A synthetic Debug arm64 iOS Simulator app had 240 Objective-C files importing SDK modules and three local frameworks. Mean app compile elapsed time was 189.7 ms per translation unit on Struo 2.57.7, versus 155.4 ms with implicit modules and 24.7 ms with explicit modules on Xcode 27.2 (27B52). These are action durations, not CPU time. Xcode's explicit compile durations exclude scanning and PCM production. Separately, a scanner prototype processed the 240 Struo invocations in 0.91 s and returned 45 distinct module/context pairs. These observations motivate the proposal; they do not measure an integrated Struo implementation, edited-build invalidation, or a whole-build speedup.

## Scope

Start with Objective-C in native Xcode-lowered targets and toolchains that provide a compatible scanner. Keep Swift compilation, other Clang languages and standalone Apple rules unchanged. The Apple prelude owns scanner selection and interpretation; no new CLI or graph model is needed.

## Discovery and expansion

Declare one scan action per target, architecture and effective Clang context, batching translation units into a toolchain-matched scanner. Scan the actual lowered commands, including per-source flags, header maps and VFS overlays. Resolve relative Xcode settings and response-file operands against the native project's working directory, not the workspace root. Run after generated headers and framework interfaces are available, not during target analysis. Use [deferred action planning](0009-deferred-action-planning.md) to expand the scan result into ordinary PCM and object actions. A compile declares only its own discovered textual inputs and the PCMs it loads, not the whole scan artifact or every candidate header. A translation unit without modular imports has no PCM dependency.

Preserve profiling, coverage and sanitizer options at the stages that consume them. Keep the existing implicit compile path for options the split cannot classify safely. Once the explicit path is selected, a scan or PCM failure fails the build rather than silently retrying implicitly.

## Cache identity and invalidation

Identify PCM actions by module name, scanner context, normalized compiler command and environment, compiler and SDK content identity, module map, exact discovered header inputs and dependency PCM identities. Compatible actions can share across builds and targets; different SDKs, architectures, macros or search resolutions must not collide. Ignore temporary scanner output paths in the identity, but retain path semantics that can affect the output. Declare generated or overlaid files at the path and content the compiler actually sees.

The scan must be invalidated by changes to flags, maps, inputs or search resolution. Hashing only previously discovered files misses added, removed or shadowing headers and module maps. Track relevant search-directory membership as well as file contents, or rescan when that membership cannot be validated. An edit that leaves a PCM and translation unit's actual inputs unchanged should not invalidate those actions even if discovery runs again.

## Rejected alternative

Combining validation once per build session with an SDK stat cache reduced time by about 9% in a matched warm compiler replay, excluding metadata setup. It leaves mutable implicit state: a shared marker can race across builds, Clang's seconds-granularity validation epoch can miss edits, and a host-specific stat cache must either participate in action identity or leave undeclared host state. The replay does not justify relaxing these correctness requirements.

## Open questions

Which toolchain interface should provide the scan on supported Xcode versions? The tested toolchain exports a scanner through libclang but does not report module-directory dependencies. Can the prelude cover search membership precisely with existing declared inputs and observations, or should the first implementation rescan when it cannot prove the lookup is unchanged?

## Release gates

1. Compare built products with native Xcode for a modular consumer and an unrelated translation unit with no modular imports. Keep Swift compilation unchanged. Use conflicting same-named headers under the native project and workspace roots to verify relative path resolution.
2. Edit a framework header and its module map separately. Verify the new behavior in the product and that only affected PCMs and translation units rebuild. Add a header or map that shadows a previous match, then remove it; compare both warm results with fresh discovery.
3. Verify that two targets with a compatible context share PCM actions, that incompatible contexts do not, and that unchanged scans and compiles reuse results where their inputs can be validated.
4. Verify real profiling, coverage and sanitizer output, the implicit path for unclassified options, and that scanner, PCM and object failures cannot return a successful build.
5. Compare the base and proposed Struo implementation in alternating pairs on the same machine for cold, no-op and edited-header builds. Report medians and pair counts, keep regressions, and report scan, PCM, compile and whole-build times separately.
