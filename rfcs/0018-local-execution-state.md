# Local execution state

Status: automatic for commands that can also build without state, which today
means Rust. Every other target kind needs an opt-in configuration.

## Implementation status

The initial implementation supports Linux local execution. Inherited kernel
leases fence cooperative compiler descendants after a forced CLI shutdown,
rather than the supervisor proposed below. Commands must preserve inherited
lease descriptors and finish writing before returning success. This is not a
security boundary for hostile commands. Other platforms fail closed.

Stateful results and the actions that read them use local CAS records that
never reach a remote tier. Their keys name no checkout, so every checkout on the
machine reuses any stored result for the same inputs, as described in
[Share results across checkouts on one machine](#share-results-across-checkouts-on-one-machine).
Compiler state stays with its checkout. The whole
managed-state prefix is reserved against ordinary filesystem declarations,
and the executor rechecks all declared source inputs after discovery recording
before committing a successful result. Deferred actions register family
ownership with the invocation-wide producer registry.

Admission can wait after an action key is prepared. The fresh pre-execution
baseline must still match every source component of that key; otherwise the
attempt fails before starting its writer. Discovered candidates remain checked
through their recorded content and the full execution baseline. A forced-queue
regression changes a source while the output lock is held, rejects publication,
then verifies the reverted source builds its own output rather than reusing
the intervening bytes.

Workspace-private commands publish pre-exit readiness events, such as rustc's
metadata notification, like any other producer. A failed producer, failed input
validation or a later publication with different bytes fails the build, and
early consumers already carry incomplete dependency identities, so no
whole-target outcome is recorded from them. Outputs copied from a state
family's `outputs` map after exit cannot be ready outputs. After successful
process completion and input validation, stable regular-file outputs can
release eligible consumers before cache capture finishes. The scoped action
retains its output locks and resource reservation through capture and verifies
the captured digests and inputs before publication. Stable directories and cache
hits release consumers after action completion, restoring cached paths before
use. Regular-file outputs of a stateful action that no completed-output
consumer can read are stored in the local tier uncompressed, under the same
digest, so restoring a deleted, changed or reverted file needs no compile.
Compressing a large executable on one codec worker dominated capture time.
Targets containing deferred
expansion and paths another action may rewrite retain the completion barrier.
Incomplete dependency identities disable whole-target outcome reuse and
recording transitively. Independent crates remain parallel. If private producer
outputs are evicted too late for safe recovery, the invocation fails and asks
for another build. Disk admission and periodic checks bound retained state and
reservations, not compiler writes
through a hard filesystem quota.

The paired warm-edit harness retains independent seed snapshots, source
patches, binary checksums and per-round timings. Snapshot restoration warms
the OS page cache. Its local-only experiment does not measure shared-output
restores or high-latency networks, and timing alone cannot establish semantic
correctness or Cargo parity. The [20-round Helix experiment](../benchmarks/head-start/helix/warm-incremental/RESULTS.md)
finds competitive core edits but leaf edits around twice Cargo's time, with
substantial no-op overhead. A later [live-checkout run](../benchmarks/head-start/helix/warm-incremental/live-profile-journal/README.md)
includes shared digest, output-capture and watcher-journal optimizations:
no-op median is 0.026 s versus Cargo's 0.084 s, core comment edits take
1.118 s versus 2.479 s, and leaf comment edits take 2.418 s versus 1.904 s.
The latter remains 27% slower by the ratio of medians. These experiments
use different state-restoration methods and must stay separate. The overall
warm-edit and all-toolchain parity goals remain unmet.

Add opt-in, workspace-local compiler-state reuse alongside shared action
caching. Preserve the existing stateless mode as the default. Measure against
Cargo with its incremental compiler enabled before claiming warm-edit parity.

## Toolchain coverage

Shared action-input digest reuse, watcher journals, host-path fingerprint
reuse, target outcomes and build-receipt validation do not select a toolchain.
They apply to eligible actions across the built-in prelude. Cache availability
batching lives in the shared CAS transport; providers without batch support
retain their fallback. Mandatory uncached work still runs and prevents a
whole-build receipt from skipping it. Receipt validation currently requires
Unix inode change markers.

Two optimizations require target-kind integration:

- Managed mutable compiler state: only eligible Rust development library and
  binary actions currently declare it. The runtime primitive is generic, but
  enabling the workspace setting does not add native incremental state to
  other compilers. The current writer-lifetime lease implementation requires
  Linux local execution.
- Dependency readiness: only `rust_library`, `rust_binary` and `rust_crate`
  currently opt into early dependency consumption. Completed-output release
  currently applies to workspace-private producers feeding opted-in consumers.
  Other consumers retain the producer completion barrier. Stable declared
  files, overlapping writes, deferred actions and analysis-time dependency
  reads must be checked before widening this contract.

The other built-in families retain their existing native reuse contracts:

| Family | Existing reuse and integration boundary |
| --- | --- |
| C/C++ | Per-source object actions and shared artifact caching; no managed mutable compiler state. |
| Apple, Xcode, SwiftPM and Swift for Android | Declared modules and native artifacts use action caching. Swift driver state and implicit module caches need separate compatibility and sidecar handling. Some Apple analysis reads dependency modulemaps before execution. |
| Android and Kotlin/JVM/Native | Declared classes, jars, resources and frameworks use action caching. Retaining cleaned output directories without stale-class removal and generated-source handling is unsafe. |
| Go | Native content-addressed `GOCACHE` survives scratch cleanup. It is shared concurrently and is not part of the managed state budget; preserve cgo-header invalidation. |
| Zig | Native cache directories survive compilation but are not managed state. Preserve backend/cacheability restrictions and validate cache ownership before migration. |
| Elixir/Erlang, Mix and Rebar | Managed reuse must account for compiler manifests, removed modules, protocol consolidation, generated inputs and native hooks before retaining cleaned build trees. |
| CMake | Exported-tree mode can preserve a native build tree. The coarse native bridge remains uncached and must not acquire a whole-build receipt shortcut. |
| Bazel | Owned actions retain their declared cacheability rules. Delegated native builds remain uncached; output bases and server lifetime are not managed compiler state. |
| JavaScript, Nx and Turbo | Resolved scripts and declared products use existing action caching and deferred restoration. Compiler-specific state such as TypeScript build information needs its own contract. |
| React Native | Delegated Xcode and Gradle builds need separate state integration; global dependency caches and retained compilation outputs have different ownership. |
| Python, Ruby, shellspec, lint, archives and containers | Shared optimizations apply where actions are cacheable. Mandatory tests still run. Native image/layer caches retain their own contracts. |

This is source-level coverage, not a cross-toolchain performance result.
Helix timings establish neither native incremental-state support nor speedup
for another family. Each new mutable-state integration needs real compiler
checks for edits, removals, configuration/toolchain changes, failed writers,
concurrency and local-only publication before a native baseline comparison.

## Evidence and goal

The Helix cache experiment measured loopback warm leaf edits at 6.767 s for
patched Struo versus 1.505 s for Cargo; warm core edits took 9.110 s versus
2.247 s. The native phase followed the Struo phase, so these measurements do
not establish statistical equivalence. The earlier controlled experiment
found that disabling Cargo incremental compilation reproduced most of Struo's
edit cost. See the [investigation](../benchmarks/head-start/helix/INVESTIGATION.md)
and [native comparison](../benchmarks/head-start/helix/cache-optimization/NATIVE.md).

The investigation also found different `.rlib` and `.rmeta` hashes for the
same final source, command and paths with different incremental histories.
That demonstrates byte nondeterminism, not semantic miscompilation. Adding
`-C incremental` to ordinary shared-cache actions would leave an untracked
input to artifact identity.

The goal is Cargo-like edit latency without making that change to the shared
cache contract. This design does not promise to close the entire gap: action
capture, graph traversal and linking can still cost more than Cargo.

## Two reuse contracts

| Contract | Shared | Workspace |
| --- | --- | --- |
| Inputs | Declared immutable inputs | Declared inputs plus managed local state |
| Lookup | Existing action cache | Local tier under a separate key namespace |
| Result identity | Existing action digest and output digests | Workspace action digest and exact output digests |
| Publication | Existing configured policy | Local tier only, shared by the machine's checkouts |
| Mutable state | None | One leased directory per state family |

A workspace result says that these are accepted outputs for these declared
inputs. It does not promise that a new execution with another compiler
history would produce identical bytes.
Content-addressed output blobs still identify exact bytes.

Track the reuse contract separately from `cacheable`. Setting `cacheable =
false` today disables target memoization and serializes otherwise independent
actions; some capture paths can still publish blobs. Neither behavior suits
local incremental compilation. Existing actions that must run, including
uncacheable test executions, must keep that behavior in either scope.

## An opt-in generic primitive

Use the existing workspace `struo.star` configuration family. Proposed syntax:

```starlark
local_execution_state(
    enabled = True,
    max_size = "2GiB",
)
```

The size is an example operator-selected disk budget, not a Rust-specific
default. Require a positive budget when enabling the feature. Store runtime
state under `.struo/`; do not introduce another manifest or dotfile.

Expose a generic execution capability and state descriptor in Starlark.
The following names and signature are proposed, not public API:

```python
state = local_execution_state(
    namespace = "rust.incremental.v2",
    key = [owner, variant, phase],
    compatibility = compiler_configuration,
    estimated_growth_bytes = state_growth_estimate,
)
run_action(
    argv = compiler_args,
    local_state = state,
    local_args = ["-C", "incremental=" + state["path"]],
    # Existing inputs, outputs, resources and discovery declarations remain.
)
```

The runtime owns path allocation, leases, recovery and storage. The prelude
owns tool knowledge, including rustc flags and compatibility components.
The Rust prelude emits this action only when the execution capability enables
local state. With the feature disabled, it emits the current stateless action
unchanged. The capability is also off for remote execution and sandboxes, so
those builds emit the stateless action from the same configuration. Reject a
stateful declaration on an unsupported executor rather than silently running
it with different semantics.

`argv` alone is the shareable command. The runtime looks for its result in every
cache tier first, and adds `local_args` to compile with state only on a miss.
The two commands must build equivalent programs, so `local_args` cannot carry
anything a program can observe. An action without `local_args` always needs its
state and skips the shared lookup.

The initial implementation supports local, non-LTO development `rlib` and
binary compilation for workspace packages. Immutable downloaded dependencies
remain stateless and shareable. Other actions can consume workspace outputs
without owning mutable state. Release/LTO, compiler plugins, remote execution
and mutable state on isolated workers require separate validation.

In `rust.star`, reject conflicting unmanaged incremental-directory flags,
including alternate codegen-flag spellings. Document that diagnostic when
implementing the feature. Generic Rust execution code must not parse rustc
flags or recognize Cargo package names.

## Keep state without a setting

Nobody should have to know about compiler state to get fast edits. When
`struo.star` says nothing, the capability is on for actions that pass
`local_args`, and `local_execution_state_enabled(optional = True)` tells the
target kind so. Actions that always need their state still require the setting.

- Use state for rebuilds only. A small record in the checkout names the families
  it has resolved before. A first build runs the shareable command, so its result
  can be shared and costs nothing extra.
- Never fail or delay a build over state. The workspace gate stays shared, and one
  process at a time owns the state through a separate lock. Another build runs the
  shareable command. So does an action whose state can't be opened, admitted or
  written. A result whose state can't be kept is still a result.
- Leave CI alone. Its results are worth more to everyone else than to its own next
  build.

A shared gate is enough here. Family leases still exclude two writers of the same
state, including a compiler that outlives its client, and output locks and input
revalidation already protect concurrent stateless builds.

A run without a usable result normally resets its state. A target kind can name the
exit codes that leave it intact. `rustc` exits with 1 for errors in the source,
drops the session it was writing and keeps the last complete one. It also names 0,
for a source that changed while `rustc` ran: the result can't be used, but the
session records the sources `rustc` read.

## State identity survives source edits

A family key uses a versioned namespace, structural owner identity and native
output variant, including host/target role and compile phase. It must not use
presentation labels, action history keys or the current source digest.
Bind storage to the local workspace instance and canonical root identity;
copying a checkout must not adopt another workspace's mutable state.

The compatibility fingerprint includes the resolved compiler/toolchain
identity, target and host configuration, profile, features, codegen/linker
options, relevant environment, command shape and state-contract version.
Use stable logical state paths when fingerprinting the command. Ensure that
toolchain identity covers supported in-place toolchain changes; do not assume
a path alone identifies the compiler.

Source contents and dependency artifact contents belong in the ordinary input
fingerprint, not the state compatibility fingerprint. Their changes trigger
compilation against retained state; rustc validates which internal work it can
reuse. Dependency identities and paths still belong in compatibility when
they change the compiler configuration. Configuration changes reset state.

Keep one current state directory per family. Do not keep a second copy or hash the entire mutable tree on each
edit. The first version uses the compiler's own state validation, as Cargo
does; it cannot prove correctness of an arbitrary tool's private cache.

Reject aliasing state descriptors and overlaps between managed state
paths and declared inputs, outputs or cleanup paths. Only the owning action
may mutate its state directory.

## Fence publication before execution

Decide for each action whether its result is private: it runs with local state, or
it reads a private output. An action reads one when it names the output, a path
inside it or a directory around it, or when it depends on the prior actions of a
target that has a private result. Decide before the cache lookup and before early
metadata publication, not after a command completes. A target outcome is private
when any of its actions is.

A target that may own state, or depends on one that may, still releases its outputs
under the stricter readiness rules above, even when every result turns out shared.

For dynamic/deferred expansion, compute the same scope before admitting a
child action. Carry it through available inputs, ready-output events,
per-action results, dependency providers, cached replay and target outcomes.
An older record with no scope can only describe a stateless action; a new
workspace-mode lookup must not reinterpret it as a private working result.
Version affected outcome schemas and keep canonical and workspace lookup
namespaces separate.

Materialize shared prerequisites through the configured provider first. Route
workspace output capture through `CacheProvider::local_tier()`, which already
returns a provider that does not mirror writes. Apply the same rule to stdout,
stderr, discovered-input records and indexes, action records, target outcomes
and every retry/capture path. No later `publish_blobs` call may promote these
results. Mutable directories are neither outputs nor CAS blobs.

Keep shared prerequisites eligible for normal shared-cache hits and writes.
An action that consumes private bytes stays private even if it
has no mutable directory of its own. This is a conservative initial fence:
a deterministic consumer keyed by exact input bytes could share safely, but
allowing that now would add another contract to validate.

This is a cache-reuse boundary, not a confidentiality feature. Explicit
artifact publication retains its own authorization rules.

## Share results across checkouts on one machine

Workspace results were first keyed with the checkout's identity and reused
only through a per-checkout record of the last success. A second worktree or a
fresh clone on the same machine therefore recompiled every workspace crate and
every dependent, although the local CAS already held valid outputs for the
same inputs.

Key workspace actions with a versioned namespace that names no checkout. The
namespace stays separate from stateless keys, so a canonical build never
reads a stateful result. Look up the local tier before acquiring state; on a
miss, compile with this checkout's state and record the result under the key.
Every result recorded for a key is an accepted output for those inputs, so
the last recorded result wins. A hit restores the stored bytes, and because
dependents key on those exact bytes, they hit as well. The machine's checkouts
thereby converge on one set of workspace outputs per input state.

Each checkout still owns an independent mutable state directory, and target
outcome records stay under each checkout's `.struo/` with the checkout
identity so copying a checkout copies no reusable records. To avoid making the
first edit in a new checkout compile cold, target kinds whose compiler state
remains valid across checkout paths opt into `portable = True` on
`local_execution_state(...)` (disallowed with `timestamp_inputs`). On commit of
a portable state family, Struo records the checkout as a candidate donor in a
bounded machine-local index under `$XDG_CACHE_HOME/struo/local-execution-state/donors/`
keyed by `(family, compatibility)`. When another checkout misses and starts
with empty or reset portable state for that family, Struo attempts a
non-blocking shared lock on an idle donor's workspace gate and family lock,
validates its state record, reserves disk budget, and clones its files via
copy-on-write reflink (`FICLONE`) with a byte-copy fallback, never hard-linking
mutable inodes. Busy, deleted, incompatible or failing donors are skipped
without blocking, falling back to empty state.

Rust does not declare portable state. It did so earlier with
`-Z remap-cwd-prefix=.`, which needs `RUSTC_BOOTSTRAP` on stable compilers. Crates
and their build scripts can read that variable, so the stateful command could build
a different program from the shareable one. Every Rust compile now uses
`--remap-path-prefix`, and a second checkout compiles its first edit from empty
state.

The measurements below predate that change.

On Helix (`rustc 1.100.1`, `ext4` without reflinks), sharing workspace crates
without donor seeding cut the [second checkout](../benchmarks/head-start/helix/runs/2026-12-20-9277f304-shared-workspace-crates/RESULTS.md)
from 13.8 s to 0.90 s (Cargo: 19.2 s), while its first edit took 10.0 s from
empty state. With [portable state seeding](../benchmarks/head-start/helix/runs/2026-12-20-9277f304-portable-local-state/RESULTS.md),
the second checkout builds in 1.11 s (base: 14.3 s, Cargo: 22.5 s) and its
first core edit drops to 4.33 s (base: 3.47 s, Cargo: 3.06 s), reducing the
combined second checkout plus first edit from 17.8 s (base) and 25.5 s (Cargo)
to 5.45 s.

Results stay in the local tier. Publishing them to a remote cache needs the
uncompressed blobs mirrored and a policy for keys that more than one machine
writes; measure that separately.

## Lease the workspace, then parallelize within it

Start with a stable workspace-wide advisory build gate. A stateful build takes
it exclusively for its execution and capture lifetime. Stateless builds that
touch the same managed outputs take it in shared mode. This prevents one
invocation from replacing a dependency while another consumes it. Existing
per-output locks alone do not protect the entire reader lifetime.

Acquire the gate before output/state leases and resource reservations. State
families inside one invocation can compile concurrently when inputs and
outputs permit; actions using the same family conflict. Retain existing
resource-pool memory admission and compiler estimates. Waiting for another
invocation must not hold the resources its owner needs to finish.

The process supervisor must own the execution lease until writers exit, even
if the CLI client dies. On client loss, cancel and reap the supervised job
before releasing the gate. A lock held only by the CLI would disappear on
SIGKILL while rustc could still write. Require an enforceable process/job
lifetime on supported hosts; refuse recovery when writer termination cannot
be established. Do not reset or collect a directory just because its original
CLI PID no longer exists.

Keep lock files outside collectible state data. Garbage collection must honor
the build gate and active family pins and must not unlink a live lock inode.
The initial tradeoff serializes overlapping stateful invocations in one
workspace, not independent crate compilations or separate workspaces.

## Commit a result only after its producers finish

1. When the action has a shareable command and reads no private bytes, look up
   that command in every tier first. Then look up the private action key in the
   local tier, using existing
   discovery/change tracking rules. Reuse a stored result only while its
   output blobs remain available locally. Missing blobs cause a miss, not a
   remote lookup. On a miss, acquire ownership and validate compatibility.
2. On a miss, reset incompatible or dirty state and persist a dirty marker
   before spawning the compiler. Mutate the directory in place.
3. After successful process-tree completion and input validation, let existing
   pipelining expose stable regular-file outputs with workspace scope. Hash the
   exact output encoding before announcing materialized paths. Pre-exit compiler
   events follow the readiness contract above; suppress deferred expansions and
   outputs another action may rewrite.
4. Capture bounded output streams into the local tier while retaining output
   locks and the resource reservation. Match captured digests to announcements
   and revalidate inputs before recording the action result and marking the
   state ready.
5. On failure, cancellation or interrupted capture, record no action result
   for that attempt. Stop and reap writers before releasing leases.
   Leave the state dirty so the next execution discards it. Preserve the
   compiler diagnostic; do not retry a real compile failure as a cache miss.

Keep stored results separate from mutable data. A result that matches the
current declared inputs and whose blobs exist is safe to restore, whichever
checkout or compiler history produced it, even after state eviction or a
failed later attempt. It does not establish that the compiler state is warm.

Persist markers with atomic replacement and the required filesystem ordering.
Bind ready state to a host boot identity; discard it after a boot change or
when boot continuity cannot be established. This avoids assuming that syncing
a small ready marker makes the entire compiler-state tree power-loss durable.
Process-crash recovery and host-reboot recovery need separate tests.

Use the existing filesystem-input contract. A complete change journal can
validate memo hits; journal gaps require ordinary input validation, not an
unchanged-input assumption. Detected input changes during execution must
prevent a new reusable result. This proposal adds no filesystem snapshot
guarantee for source files that another process edits while rustc reads them.

## Bound retention and report the costs

Reserve declared working-growth estimates before admitting stateful actions;
charge retained state against the configured disk budget. Reclaim unpinned
least-recently-used families first. Limit record sizes using existing bounded
record conventions. If space cannot be reserved, stop with an actionable
diagnostic that explains how to free space or disable the feature. Do not
switch to shared scope halfway through a build after lowering stateful actions.

Check actual usage after execution and discard over-budget state. Monitor
free-space pressure during execution and cancel writers before exhaustion.
Reservations and monitoring do not impose a hard filesystem quota: a child
can temporarily exceed its estimate. Report that limitation on hosts without
quota enforcement; do not advertise a hard disk cap there. Do not delete active
state to satisfy another action's reservation.

Record state reuse/reset reasons, lock wait, compiler time, graph overhead,
capture time, retained bytes and reuse scope through structured tracing and
build evidence. Distinguish a local working-result hit from a shared cache hit
and from a compiler run that reused internal state.

## Implementation slices

- Add the generic declaration, workspace identity, gate, state lifecycle and
  local result store. Validate them with a small executable fixture that
  produces history-dependent bytes. Keep the feature disabled.
- Thread reuse scope through scheduling, ready outputs, discovery, capture and
  target/deferred replay. Verify that a recording remote server receives no
  private reads or writes while shared prerequisites still work.
- Integrate development compilation in `rust.star`, then exercise dependency
  edits, compatibility changes and recovery against real rustc. Update the
  public Starlark modules reference, configuration reference and native guide
  together with the implementation, not as an already available feature.
- Extend the existing benchmark harness and collect the acceptance matrix
  below. Enable this opt-in for the social benchmark only after those checks.

The frontend owns the descriptor and validation. Core execution owns lifecycle
and leases. CLI graph execution owns scope propagation and local memo replay.
The existing local CAS handles output bytes; no new provider wrapper is needed.

## Correctness and performance gates

Keep public-contract regression tests that reject these plausible failures:

- Two distinct prior histories produce different bytes for identical final
  inputs, but neither artifact enters a remote cache. Verify traffic,
  not just a policy enum. A canonical build still produces/retrieves its own
  stateless result.
- Edit a dependency's behavior and run a dependent binary to check the changed
  result. Compare incremental and clean execution semantics, not artifact
  byte equality. Include edit/revert and add/delete/rename inputs.
- Change toolchain, features, profile, relevant environment and host/target
  role; incompatible state must not be reused. Separate workspaces must not
  adopt each other's state.
- Kill a compiler while a dependent consumes ready metadata, fail output
  capture, lose a blob, interrupt the owner, reset the change journal, reboot
  and hit disk pressure. No partial successful result may escape. Preserve
  signal behavior and useful compiler failures.
- Race overlapping invocations and garbage collection. Verify writer lifetime
  after forcibly killing the CLI client, check dependency outputs, and confirm
  independent crates still run within the resource pool rather than
  serializing behind `cacheable = false`.

For Helix, pin the project commit, Struo patch, toolchain, profile and exact
edits. Keep native incremental compilation enabled and use independent,
equivalent warm snapshots at stable paths. Preserve workspace identity when
restoring managed state; do not bypass recovery checks to warm the benchmark.
Time neither snapshot copies nor dependency downloads.

Measure four distinct conditions: unchanged warm build, output-only shared
restore followed by its first edit, first edit with actual compiler state,
and a sequence of subsequent leaf/core edits. Include a behavioral edit in
addition to the existing comment edits. A shared output restore cannot
reconstruct compiler state; report that first-edit cost even if it loses.

Interleave native and Struo trials with balanced ordering. Reuse the existing
loopback, home and 50/150 ms RTT profiles and record bandwidth, HTTP traffic,
compile counts, state resets and stage timings. Retain raw samples and setup
patches. Use at least 20 observations per timing cell for an exploratory p95,
report sample count and uncertainty, and distinguish build p95 from request
p95. Three-run medians do not support a tail-latency or parity claim.

The performance target is warm leaf/core median time no worse than Cargo,
with no material no-change or p95 regression. Report paired ratios and
uncertainty; if the data cannot establish parity, describe the measured gap.
Profile remaining overhead instead of changing the native baseline or hiding
slow network/first-edit cases. This local-state work does not resolve the
separate high-latency fresh-restore bottleneck.

## Alternatives and remaining risks

Adding an unmanaged incremental flag would contaminate ordinary action
identity. Disabling caching for whole targets would lose memoization,
parallelism and shared prerequisites. Both reject the desired contract.

Content-addressed state snapshots could make history an explicit immutable
input. Defer them until measurements justify hashing, copying and transferring
compiler trees. Sharing outputs without state, as below, keeps that cost off
the edit path; a checkout that adopts another's outputs starts its next edit
with whatever state it has.

Compiler cache correctness remains rustc's responsibility. Incorrect reuse in
the compiler, unexpected environment dependencies or unstable output paths
would defeat the performance or correctness assumptions. Semantic differential
tests, reset telemetry and the first real warm-edit experiment are the earliest
checks. Broader cache-scope relaxation, remote state transfer and a new social
video are outside this design task.

## Cargo comparison and cross-toolchain applicability

Cargo `5f94df4789f005f9a352888e8355ffc645b7ed0e`, the revision shipped with
Rust 1.99.0, does not serialize compiler artifacts into a CAS before releasing
dependents. Its ordinary completion path runs the compiler, translates dep-info,
updates small fingerprint records and marks the job complete. Rustc owns the
transactional incremental directory. Cargo invalidates the old success
fingerprint before a rebuild, while rustc preserves its previous committed
session after failure. These are separate responsibilities.

Sources: [compiler completion](https://github.com/rust-lang/cargo/blob/5f94df4789f005f9a352888e8355ffc645b7ed0e/src/compiler/mod.rs#L494-L547),
[success invalidation](https://github.com/rust-lang/cargo/blob/5f94df4789f005f9a352888e8355ffc645b7ed0e/src/compiler/fingerprint/mod.rs#L518-L550),
and [rustc session ownership](https://github.com/rust-lang/rust/blob/b940084d7eb6a299eb4bfeb8e34901bc051e7ac4/compiler/rustc_incremental/src/persist/fs.rs#L4-L99).

Cargo propagates dependency dirtiness before compilation rather than waiting
for content-equivalent rebuilt outputs. Keep Struo's content-equivalence
benefit. Do not substitute Cargo's mtime-only checks or immutable-by-location
assumptions for sound declared-input validation.

The registered target-kind audit distinguishes the following work:

| Current behavior | Families | Required intervention |
| --- | --- | --- |
| Native caches already retained | Go, Zig, Konan data, native Bazel delegation | Measure shared runtime costs before replacing existing caches. |
| Independent actions already exposed | C/Clang, owned Bazel | Keep fine-grained scheduling and content equivalence. |
| Native work trees reset | Coarse non-exported CMake, several Mix paths, React Native Apple | Introduce bounded, exclusively owned work trees with tool-specific compatibility and failure contracts. |
| Replacement input staging removes working state | JavaScript, React Native | Separate staged inputs from mutable native working state. Removing explicit cleanup does not change replacement-copy semantics. |
| Bounded compiler-supported incremental integration | Unoptimized non-explicit Swift module compilations; pure Kotlin/JVM libraries and binaries with Kotlin 2.4.21 and JDK 17 | Retain compiler-owned files privately and publish regular files only after successful input validation. Runtime remains Linux-only. |
| Whole-module compilation without native incremental integration | Other Apple Swift actions, Android, Kotlin Native, Swift Android, mixed Java/Kotlin, JVM tests | Add compiler-supported incremental integration rather than retaining potentially stale class/module outputs. |
| Native executor or script determines state | Nx, Turbo | Measure the resolved executor and preserve its actual state contract. |
| No common compiler-state lifecycle | Python/Ruby, test/lint adapters, OCI assembly and BuildKit bridges | Investigate startup, discovery and shared capture overhead; do not invent compiler-state retention. |

Apple explicit-module scan scratch is distinct from retained compiled module
artifacts. BuildKit exported-cache cleanup is distinct from pruning daemon
state. Go and Zig's retained caches do not prove incremental parity, and
module-wide Java/Kotlin compilation is not equivalent to invoking Gradle's
incremental compiler integration. No cross-family timing claim follows from
this source audit alone.

The shared host-file digest cache, fresh generated-input validation and
duplicate-output CAS reuse are applicable independently of target kind.
Compiler-specific state descriptors remain in Starlark. The managed-state
primitive still requires Linux; Apple adoption requires platform lifecycle
support rather than removing that guard.

Swift lowering uses private output-file maps, driver dependency records and
module-cache storage. Configuration and dependency-input changes reset the
family. A generic timestamp-input guard compares content digests and whole
Unix seconds before execution, resetting state for changed content without a
strictly newer timestamp tick. The Swift 6.2.4 native probe reproduced skipped
real same-second edits without this guard. Explicit modules, WMO, optimization,
mixed/bridging compilation, plugins and coverage remain stateless.

Kotlin/JVM uses the public Build Tools API, checksum-pinned at 2.4.21, with
configuration tracking, source-removal detection and dependency snapshots.
It retains private classes/cache and packages a fresh deterministic JAR.
The short-lived compiler JVM stops at first-tier JIT. Archive snapshots are
reused by SHA-256 content; directories are resnapshotted. No unmanaged compiler
daemon bypasses action ownership or memory admission.
Only pure single-fragment `.kt` library/binary builds on Linux/JDK 17 with
JVM targets 1.8, 11 or 17 qualify. Missing javac, inherited JVM options and
unsupported features retain the original stateless action. Native probes
check untouched-class mtimes, changed method bytecode, removed class/module
metadata, dependency constants, target-bytecode versions, executable manifest
and cold/warm JAR equality. These are correctness checks, not Gradle parity.

The watcher journal now retains the latest change per distinct path instead
of a fixed number of events. Repeated native artifact writes no longer evict
source history merely by repeating. It keeps separate source/output limits
and rejects queries after unknown events, gaps or lost path history. A
[native-build control](../benchmarks/head-start/helix/warm-incremental/journal-control/README.md)
confirmed the source edit and graph reuse in three trials with about 28,000
events each, where the old journal returned unknown history in all three.
This fix applies independently of the target kind; its measured workload is
Helix, not a cross-toolchain performance result.

Local readiness now precedes CAS sealing for eligible workspace-private file
outputs. Capture remains in the producer's scoped future under its output locks
and resource reservation, rather than running in a detached task. Materialized
directory children bypass restoration; their directory contents still enter
the input fingerprint. Announced and captured digests must match before action
result publication, and incomplete dependency identities propagate transitively
to prevent whole-target memo publication with placeholders. Cancellation must
not allow stale capture to race a later writer, and persistent action results
must never reference unverified or absent blobs. Measure the ownership and
validation cost as well as the compression it overlaps. Retaining
state after failure requires a separate target-kind contract; rustc's
transactional behavior is not a generic promise about native tools.
