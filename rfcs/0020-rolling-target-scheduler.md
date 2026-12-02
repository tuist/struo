# Readiness-based scheduling within a target

Status: proposed

Start the next ready action when an action finishes, rather than waiting for its entire batch. Treat cache restoration and producer repair as filesystem operations that the scheduler must account for before increasing overlap.

## Motivation

In one cold build of an iOS Simulator app with Swift code generation and 300 Objective-C translation units, 285 of 300 Clang actions (95%) started after Swift code generation finished, leaving about seven seconds of Clang work on the tail. This is observed timing, not a projected speedup. Any Clang action that needs the generated Swift header must still wait for it. The scheduler should not leave a resource slot unused just because another, unrelated action in its batch is still running.

## Scope

Change scheduling inside a target, not target-level scheduling, cache keys, or the execution-domain model in [RFC 0014](0014-executors-and-resource-domains.md). Keep ordered, uncached and deferred actions as fences. No new target-kind or command-line options are needed.

## Readiness and admission

Between fences, use declared path conflicts to derive blockers, including read-after-write, write-after-read and write-after-write conflicts. Refill slots from a declaration-ordered ready queue under existing resource reservations and admission rules. A producer releases dependants only once their required inputs are available and stable, including when those inputs come from the cache. An action's input snapshot must remain valid while it consumes it.

Collect digests and evidence in declaration order. On failure, stop admitting work, drain actions already running and report the earliest declared failure among actions that ran. Completion order may change, but must not change which output version a consumer reads.

## Decision needed: what does cache recovery own?

On Struo 2.56.3, a one-slot build can already restore a producer's historical input over a path a later action wrote. It does this while rebuilding a cached output whose blob disappeared after the cache probe. The build returns success with the newer output reverted. A batch barrier prevents concurrent access, but does not protect an already published output. Removing that barrier would also expose in-flight readers and writers to recovery. A cached directory restore can touch descendants beyond the consumer's listed input.

One option is to schedule restores using their actual read and write sets and run producer repairs against isolated historical inputs, publishing only outputs the producer still owns. Another is to schedule ordinary restores by their actual paths, but make producer repair an explicit fence: stop admission, drain work, run the repair, and verify or republish newer outputs before admitting more work. Waiting alone does not fix the one-slot case. If the executor cannot preserve already published outputs, fail the build rather than returning success with stale content. Which recovery contract should the executor enforce before replacing the batch barrier?

## Release gates

1. Compare published outputs and digests against fixed batching for successful builds, and verify stable failure selection when already-started actions fail in different orders.
2. Show that a ready action can take over a slot from an unrelated slow batch, while overlapping paths, cached directory descendants and generated-header inputs respect their dependencies.
3. Force eviction after a cache hit with one slot and while another action is active. Preserve the newer output and the consumer's expected input, or fail explicitly if recovery cannot satisfy both.
4. Measure action start times and cold build wall time separately on the same mixed-language target. The measured late action share is not itself a wall-time saving.
