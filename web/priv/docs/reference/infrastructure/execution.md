# Execution Provider Contract

An execution provider runs one prepared command in an isolated environment.
Struo decides what to run, when, and whether a stored result can be used instead. A
provider does not receive the graph and does not need to implement target
kinds or test selection.

Start with the [provider guide](/reference/infrastructure/providers). There are two
ways to run commands for Struo:

- **Serve the Bazel Remote Execution API (REAPI).** Choose this if you can, also when what
  you sell is machines, because you need no adapter and existing servers can run on them. Read
  [REAPI execution](#reapi-execution); Struo handles the rest of this page.
- **Offer machines through an API of your own.** An adapter in Struo creates a machine
  for the command, copies files in and out as archives, and deletes the machine. The
  rest of this page says what the adapter and your service must do.

## REAPI execution

A `kind = "reapi"` service needs the [cache services](/reference/infrastructure/cache#existing-reapi-transport)
and these calls of `build.bazel.remote.execution.v2.Execution`:

- **`Execute`:** starts an action whose inputs Struo uploaded to the content store.
- **`WaitExecution`:** reattaches to a running operation by name after a dropped
  stream. Return the name in the first update of `Execute`.

Struo submits an action at most three times and reattaches at most five times.
It waits for the action's timeout, ten minutes when none is declared, plus 20 minutes
for queueing and transfers.

Fail the call itself when the service has a problem. Struo reacts to these codes:

- **`RESOURCE_EXHAUSTED`:** the service is busy. Struo waits, from 0.5 up to 10
  seconds, and asks again. This doesn't count as a submission.
- **`UNAVAILABLE`:** Struo reattaches, or submits again when it has no operation name.
- **`NOT_FOUND` from `WaitExecution`:** the operation is lost. Struo submits again.

When the action has the problem, finish the operation and set `ExecuteResponse.status`.
The same codes mean something else there:

- **`UNAVAILABLE`:** the worker failed. Struo submits again.
- **`FAILED_PRECONDITION`:** an input is no longer stored, if the details hold a
  `PreconditionFailure` violation of type `MISSING`. Otherwise no worker offers what the
  action asks for.
- **`INVALID_ARGUMENT`:** the worker rejected the action.
- **`RESOURCE_EXHAUSTED`:** the action exceeded a worker limit, such as the size of its
  outputs.
- **`DEADLINE_EXCEEDED`:** the action passed its timeout. Include the `result` if there
  is one.

## Prepared Command

Struo passes these values to an execution adapter:

- **`argv`:** argument vector with a program and separate arguments. Preserve
  boundaries, including spaces, quotes, empty arguments, and metacharacters.
- **`env`:** selected environment entries. Do not forward the caller's whole
  environment or provider credentials.
- **`cwd`:** optional workspace-relative directory. Existing sandbox adapters
  resolve it beneath `/workspace`; absent means the workspace root.
- **`inputs`:** declared workspace-relative paths, including dependency
  outputs. Transfer only this boundary, not the entire checkout.
- **`outputs`:** declared workspace-relative paths to retrieve after an
  accepted exit code.
- **`resources`:** declared resource request used for admission. A request is
  not proof of guest-side enforcement.
- **`timeout_ms`:** optional action deadline. Hosted setup, reconciliation,
  transfers, and execution must fit within the action budget; cleanup has
  separate bounds.
- **`success_exit_codes`:** accepted command exit codes, normally `[0]`. A
  nonzero accepted code can still produce valid outputs.
- **`lease`:** owned admission permit. Keep it alive while execution,
  staging, capture, or cleanup still consumes resources.

An action can also name paths to remove (`clean_paths`) and directories to create
(`create_dirs`) before its command runs. An adapter that supports this does it on the
worker after copying the inputs, and then copies again the inputs that belong in a
removed directory, such as argument files. An adapter that cannot do it rejects the
action. File actions such as `write_path` and `copy_path` still run on the computer
that runs Struo.

Archive transfer works when Struo runs on Linux or macOS. On other systems the
action fails, because Struo cannot unpack there without following unsafe paths.

Struo also passes the provider's name, the image or template, and optionally an
account and a project. Enforce those requirements or reject the action. Never ignore
them silently.

Resolve workspace placeholders in `argv` and `env` against the guest's
workspace root. Preserve argument boundaries
even if a provider API only accepts a command string. A service that only
accepts a command string is not a reason to require a shell for every action.

## Service Operations

There is no universal wire API for these operations today. A new adapter maps
its service's endpoints onto this lifecycle:

1. **Create.** The service allocates a fresh isolated environment from the
   requested image/template and returns a stable machine id. The adapter
   authenticates, journals ownership before the request, attaches the operation
   marker, and registers cleanup when the id arrives.
2. **Find owned machines.** The service returns ids and exact ownership
   metadata and makes truncation/pagination visible. The adapter reconciles
   uncertain creation or deletion without touching another operation's machines.
3. **Transfer inputs.** The service accepts a bounded file/archive transfer
   without publishing incomplete content as ready. The adapter packages
   declared inputs, preserves modes and safe links, and unpacks into a clean
   execution root.
4. **Execute.** The service runs the command with its cwd/environment, returns
   exit status, and exposes stdout/stderr. The adapter preserves argument
   semantics, applies the deadline, and captures streams with backpressure or
   bounded staging.
5. **Retrieve outputs.** The service returns the declared files/directories
   after an accepted exit. The adapter validates and stages all returned
   content before installation in the local workspace.
6. **Delete.** The service terminates and removes the machine; already missing
   counts as deleted. The adapter awaits bounded cleanup on success and
   failure, retains uncertain records, and releases resources only when their
   work ends.

Do not install Struo on the worker just to reconstruct the graph. The worker
needs the action's tools and transfer/process facilities. The current hosted
archive adapters also require `tar` and their setup utilities in the guest.
Those are requirements of these transports, not a mandatory wire format for
all future providers.

## Input and Output Safety

Inputs may include files, directories, executable modes, and safe symbolic
links, such as package-manager executable links. Do not flatten directories,
dereference arbitrary links, or upload undeclared host paths.

On an accepted exit, retrieve only declared outputs. A missing declared output
is a failure. Reject traversal, absolute paths, undeclared entries, unsafe
links, and unsupported archive entry types. Do not extract remote archives
directly into the customer's workspace. Stage and validate first, then install
with rollback if a multi-output installation fails.

On an unaccepted exit, return the original exit status and captured streams;
do not publish successful outputs. Separate command failure from transport,
policy, validation, timeout, and cleanup failures. The existing adapters return
the status and stream digests. Struo captures
installed output values and publishes cache results.

## Environment and Policy Enforcement

- The environment must supply the declared tools and compatible OS/architecture.
  Use an immutable image or template reference for reproducibility. Existing
  adapters do not prove immutable identity from a mutable label.
- Provider credentials authenticate control and transfer requests. They are
  not action inputs and are not forwarded to the process.
- Check requirements before you create a machine that costs money. The table below
  shows which ones Struo's adapters accept; the others reject the action.
- A new adapter must either enforce a policy and demonstrate it in tests, or
  keep the same explicit refusal. Never downgrade network denial or tenant
  isolation to best-effort behavior.
- Executor failure must not implicitly fall back to another executor. Cache
  unavailability policy is separate from execution placement.

| Requirement of an action | Accepted by |
| --- | --- |
| Denied network access | Tuist macOS sandboxes |
| stdout or stderr sent to a file | Tuist workers and macOS sandboxes, REAPI |
| An account or project for execution | Tuist workers and macOS sandboxes, Northflank, Vercel |
| A [pinned toolchain](/reference/manifest#toolchain-instances) | Tuist macOS sandboxes. Others reject it with `toolchain_guard_unavailable`, because Struo must supervise the command to check the installation |
| Changed storage of symbolic links in outputs | None |
| Secrets | None. These actions always run on the computer that runs Struo |

When adding a service, specify how Struo selects it, which policies it can
enforce, and which resource budget it uses.

## Resource and Transfer Budgets

Local processes and local virtual machines consume the host resource domain.
Hosted providers consume the remote request domain and still reserve bounded
host memory for packaging, transfers, capture, and validation. Aliases share
the scheduler's remote request quota; another name does not create more
capacity. The service must enforce physical machine and tenant quotas itself.

Use Struo's admission permits and shared staging and capture pools.
Do not create an unbounded transfer or
machine fan-out outside admission. Keep permits alive through background work
and cancellation cleanup.

Struo limits response and frame sizes, archives, entries, metadata, capture, staging,
and transfer progress. Stream large data through bounded buffers and temporary
files. These client limits are not guest memory enforcement or a bound on the
whole client's resident memory.

A path in an output archive can have at most 64 components. Parent directories count
against the limits on entries and metadata, even when the archive doesn't list them.

A quiet command is not a stalled transfer. Transfer inactivity defaults to
30 seconds; after an upload's body ends, acknowledgment has a separate
five-minute bound. A declared action timeout bounds the foreground sequence.
Cleanup runs outside that deadline with its own time limits, even if the
foreground action has already timed out.

## Ownership, Cancellation, and Cleanup

Struo's shared lifecycle for hosted machines provides the ownership journal,
creation ownership, reconciliation, and
deletion retries. Integrate it instead of relying only on a `finally` block.

1. Persist a creation intent before sending the create request. Include the
   unique `struo-operation` marker in provider metadata.
2. Create on an independently owned task. If cancellation wins the race, a
   late create response must still register and run cleanup.
3. Persist the machine id when known. Do not blindly retry creation: an error
   or timeout does not prove that no paid machine was created.
4. Await deletion on normal success and failure. On cancellation while the
   runtime is active, keep the execution permit with the cleanup task.
5. Retain uncertain creation and failed deletion records for bounded
   reconciliation on a later action. Never delete by a guessed id or a label
   without checking the current exact operation marker.

For this, the adapter supplies the account it works in, a credential, and calls that
find and delete machines. It makes the calls for transfers and commands itself.

Authenticated lookup must distinguish a complete absence from an incomplete
or untrusted listing. Another credential's empty listing cannot establish
that an old machine is gone. Reconciliation skips live owners and never
deletes a foreign operation's machine.

The journal is bounded and refuses new creation when its allowance is full.
It is not a guarantee against all orphans: lost state, revoked credentials,
runtime termination, or a provider refusing deletion can still leave machines.
Supply a provider-side finite lifetime or equivalent automatic termination
policy and an operator recovery procedure.

If cleanup fails after a successful command, report failure rather than a
clean success. If both command execution and cleanup fail, preserve the
original failure and log the cleanup failure without secrets.

## Acceptance Checks

Use disposable machines and a fault-injecting transport, then repeat the
essential scenarios against your real service. Force cache misses so a cache
hit cannot bypass the executor being tested.

1. **Dependency tree with executable files and safe links:** exact declared
   input tree and modes available at the requested cwd.
2. **Arguments containing spaces, quotes, empty strings, and metacharacters:**
   same argv and selected environment, without accidental shell evaluation.
3. **Accepted nonzero exit versus unaccepted exit:** outputs returned only for
   accepted codes, preserving status and streams.
4. **Missing, malicious, or partially installable outputs:** failure without
   unsafe publication; failed installation rolls back earlier outputs.
5. **Oversized/stalled transfer or excessive capture:** bounded failure and
   cleanup, without unbounded memory or staging growth.
6. **Upload, startup, execution, deadline, or deletion failure:** cleanup is
   attempted and awaited without hiding the original failure.
7. **Lost create response, cancellation, credential rotation, or foreign marker:**
   no duplicate create or foreign deletion; ownership records retained and
   permits held through cleanup.
8. **Unsupported policy or tenant requirement:** refusal before allocation,
   never silent weakening.

Inspect the provider's inventory after failure and
cancellation scenarios and verify that the service's lifetime safety net
handles client disappearance. See [what to publish first](/reference/infrastructure/providers#before-customers-use-it)
before enabling customers.
