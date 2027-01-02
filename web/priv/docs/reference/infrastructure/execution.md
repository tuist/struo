# Remote execution contract

An execution provider runs commands for Struo on its own machines. Struo decides what to run and
when, and whether a saved result can be used instead, so the provider only ever sees one command
with its files. It doesn't have to know about the graph or about tests.

Start with the [provider guide](/reference/infrastructure/providers). There are two
ways to run commands for Struo:

- **Serve the Bazel Remote Execution API (REAPI).** Choose this if you can, also when what
  you sell is machines, because you need no adapter and existing servers can run on them. Read
  [REAPI execution](#reapi-execution); Struo handles the rest of this page.
- **Offer machines through an API of your own.** An adapter in Struo creates a machine
  for the command, copies files in and out as archives, and deletes the machine. The
  rest of this page says what the adapter and your service must do.

## REAPI execution

A `kind = "reapi"` service needs the [cache services](/reference/infrastructure/cache/reapi#services)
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

## What the adapter receives

For each command, Struo hands the adapter:

| Value | What to do with it |
| --- | --- |
| `argv` | The program and its arguments, separately. Keep them apart, also when one is empty or holds spaces, quotes or shell characters |
| `env` | The environment variables to set. Add neither your own credentials nor the rest of the caller's environment |
| `cwd` | The directory to start in, relative to the workspace. Struo's own adapters use `/workspace` as the workspace |
| `inputs` | The files and directories to copy to the machine, and nothing else from the checkout |
| `outputs` | The files and directories to bring back |
| `success_exit_codes` | The exit codes that count as success, normally `[0]` |
| `timeout_ms` | The deadline, when there is one. It covers setup, transfers and the command, but not deleting the machine |
| `resources` | The CPU and memory the command asked for |
| `clean_paths`, `create_dirs` | Paths to remove and directories to create before the command. Copy the inputs first, do this, and then copy again any input that was in a removed directory |

Struo also passes the provider's name, the image or template, and an account and project when they
are set. `argv` and `env` can contain placeholders for the workspace's location. Struo's shared code
replaces them once you tell it the workspace's path on the machine. If your service takes only a command string, quote the arguments so
that they arrive unchanged.

Do what each value asks, or refuse the command. A provider that ignores one silently gives people
results they can't trust.

Copying files as archives works when Struo runs on Linux or macOS. Elsewhere the command fails,
because Struo can't unpack an archive there without following unsafe paths.

## What your service must offer

There is no common protocol for these operations, so the adapter translates each one into calls
to your service:

1. **Create a machine** from an image or template, and return an ID that doesn't change. The
   service must store a label with it, so that the adapter can recognize its own machines.
2. **List machines** with their labels, and say when a list is incomplete.
3. **Receive the inputs.** Keep which files are executable, and links that stay inside the
   workspace.
4. **Run the command** in its directory with its environment, and return the exit code, standard
   output and standard error.
5. **Return the outputs** after an accepted exit code.
6. **Delete the machine.** Deleting one that is already gone counts as success.

The machine needs the tools that commands use. Struo's own adapters also need `tar` there. You
don't have to install Struo.

## Check what comes back

Treat the machine's answer as untrusted, because the command that ran there may be faulty or
hostile:

- Bring back only the declared outputs. A missing one is a failure.
- Refuse absolute paths, paths that leave the workspace, unsafe links, and anything that isn't a
  file, directory or link.
- Unpack into a temporary directory and check everything before you move it into the workspace. If
  moving one output fails, put the earlier ones back.

After any other exit code, return the code and what the command printed. You don't have to bring back
outputs then. Tell people whether the command failed, or a transfer, a limit, the deadline or the deletion did.

## Refuse what you can't do

Check a command's requirements before you create a machine that costs money. These are the ones
Struo's adapters accept today; all others refuse the command:

| Requirement | Accepted by |
| --- | --- |
| No network access | Tuist macOS sandboxes |
| Standard output or error written to a file | Tuist workers and macOS sandboxes, REAPI |
| An account or project for execution | Tuist workers and macOS sandboxes, Northflank, Vercel |
| A [pinned toolchain](/reference/modules/toolchains#run-toolchain-actions-on-workers) | Tuist macOS sandboxes. On others the command fails with `toolchain_guard_unavailable`. Struo has to start a helper program on the machine that checks the installation before and after the command, and an adapter can't offer that yet |
| Changed storage of symbolic links in outputs | None |
| Secrets | None. Struo never sends these commands to a provider. They run on the computer that runs Struo |

If you accept a requirement, show in a test that you enforce it. Name images by digest rather than
by a label that can move, so that people know what their command ran on. When your service fails,
report the failure. Don't run the command somewhere else instead.

## Stay within limits

Struo decides how many commands run at once, and every machine and transfer has to count toward
that. Don't start more on the side, and count a command as running until its machine is deleted.
Your service still has to limit CPU, memory and the number of machines per customer, because the
`resources` Struo sends are a request.

Stream large files through temporary files instead of holding them in memory. Struo limits the
size of responses and archives, and a path in an archive can have at most 64 parts.

A transfer that makes no progress for 30 seconds fails. After an upload ends, your service has five
minutes to confirm it. A command that prints nothing is not stalled.

## Never leave a machine behind

People pay for a machine until it is deleted, also when Struo crashed or the connection dropped
right after it was created. Struo has shared code for this, which records each machine and deletes
it later if it has to. Use it instead of deleting machines only at the end of the command. Your
adapter gives it the account it works in, a credential, and the calls to find and delete machines.
It works like this:

1. Before asking for a machine, Struo writes down that it will. The request carries a unique
   `struo-operation` label.
2. If someone cancels while the request is under way, a machine that still appears is recorded and
   deleted.
3. A create request that fails or times out is not repeated, because the machine may exist anyway.
   During a later command, Struo looks for the label and deletes the machine if it finds one.
4. Struo waits for the deletion, also after a failure. If it can't confirm one, it tries again
   during a later command.
5. It deletes a machine only after checking that the label is its own, never by guessing.

An incomplete list, or one fetched with another credential, doesn't prove that a machine is gone.

This can't catch everything, such as a credential that was revoked too early. So give every
machine a maximum lifetime in your service too. Struo stops creating machines when too many
deletions are unconfirmed.

When the command succeeded but the machine couldn't be deleted, report a failure. When both failed,
report the command's failure and log the other one without secrets.

## Test the adapter

Try these with throwaway machines, first with a connection that you can make fail, then against
your real service. Make sure nothing comes from the cache, or the adapter isn't tested.

| Try | Expect |
| --- | --- |
| Inputs with executable files and links | The same files and modes on the machine |
| Arguments with spaces, quotes and shell characters, and an empty one | The program receives them unchanged |
| An accepted nonzero exit code, and one that isn't accepted | Outputs only for the first. Exit code and printed text for both |
| A missing output, or an archive with an unsafe path | A failure that leaves the workspace as it was |
| A transfer that is too large or stops halfway | A failure and a deleted machine, without growing memory use |
| A failure in each step, and a passed deadline | A deleted machine and the original error |
| A lost reply to the create request, and a canceled command | No second machine, and nothing left behind |
| A machine with someone else's label | It is left alone |
| A requirement you don't support | A refusal before any machine is created |

Afterwards, look at the list of machines in your service. Also stop Struo by force during a command
and check that your own lifetime limit removes the machine. Then see
[what to publish first](/reference/infrastructure/providers#before-customers-use-it).
