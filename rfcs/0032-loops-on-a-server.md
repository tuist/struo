# Loops on a server

Status: implemented in Struo; servers implement the loop run service, including launch and worker tokens

A loop should be able to run on a server the same way it runs on a laptop: someone asks the server to run `loops/fix-issue` at a commit, a worker advances the run, people watch each step in the dashboard, and a step that needs permission waits until someone with the right role grants it. The CLI stays the engine that advances a run. The server adds four things: an API that starts a run at a commit, a run store that every worker shares, a record of each run it can show, and grants that only a person on the server can give.

This builds on [RFC 0002](0002-engineering-loops.md) for activation and the controller contracts, [RFC 0008](0008-live-run-event-protocol.md) for the event stream, [RFC 0028](0028-agent-loops.md) and [RFC 0030](0030-writing-loops.md) for loops, and RFC 0031, in review, for secrets and access records. Nothing here names a forge, a model provider, or a server product. Tuist is the first server that implements it.

## The story

A maintainer opens issue 412 in the dashboard and presses "Run fix-issue". The server starts a run of `loops/fix-issue` at the head of `main` with the issue as its `issue` input, and the run appears under the issue with its steps listed in order.

The loop's first step asks Claude to write the fix. Before it, the file says:

```python
require(granted("send-code-to-claude", by = "maintainers")),
edit("write", agent = claude(prompt = "prompts/write.md")),
```

So the run stops, and the dashboard shows a maintainer what the guarded steps can do: "`write` may send this repository's code and the issue's text to `api.anthropic.com` and read the secret `anthropic`." The maintainer grants it. The run continues: the agent writes a commit, the tests run with 41 of 43 actions from the cache, and the review finds a missing test. The run goes back to `write`, so the dashboard asks for the grant again for the new attempt. Once the second attempt passes, the loop opens a pull request. Every step, every secret read, and every proxied request shows up on the run's page as it happens.

A week later someone wants to know why a commit was merged. The run's page answers: which agent wrote it, which checks passed at that exact commit, who granted the model access and what they were shown, and which step read the forge token.

## What the server adds

| Piece | Who decides | What Struo sends | What Struo reads back |
| --- | --- | --- | --- |
| Run at a commit | A person or an API client with the right role | Nothing; the server starts a worker | The run: loop, commit, inputs, and run id |
| Run store | The worker holding the run's lease | The run's state after each step | The run's state and lease |
| Run record | The worker, as it advances | Loop events, step events, access records | Nothing |
| Grant | A person on the server | A grant request listing what the guarded steps can do | The grant, read again at every evaluation |

### The definition comes from activation

A loop's rules come from its definition revision, never from the commit it checks (RFC 0028). On a server, that revision is the project's activated generation, as RFC 0002 defines activation. When a generation is activated, a worker evaluates it once and uploads a data-only record for each loop target with `struo loop activation --publish`: its label, the JSON Schema of each input, the input path its key comes from, and the definition digest, which covers the evaluated loop, including everything the modules it loads contribute, its package's files, and the root manifest. The server reads only that record, so it never evaluates project code.

`StartLoopRun` admits only a commit reachable from the head of an activated branch, such as `main`. The run records the activated revision as its definition revision and reads its rules from there, never from the commit, which is only what the run checks. Starting at any other commit, such as a pull request head from a fork, is refused when the call is made. Accepting those as candidates, with the sandboxing RFC 0030 gives agent commits, is left for later.

When an activation changes a loop's digest, the server fences that loop's running runs, as a new definition fences a local run. A worker refuses to advance a fenced run, and a person restarts it to pick up the new rules.

### Run at a commit

```text
StartLoopRun(project, loop = "loops/fix-issue", commit = "4be1c09d...", inputs = {...}, request_id)
  -> { loop_run_id, key, definition_revision, status_url }
```

- Only principals with the project's `loops.start` permission may call it. The server sets who has it; the call carries no authority beyond its caller's.
- The server validates `inputs` against the activated record's schemas and computes the run's key from them.
- The server serializes starts by loop and key. A request for a key whose run is still going returns that run when the inputs and commit match, and is refused with the difference otherwise. A request for a key whose run finished, failed, or was fenced returns that run unless it sets `restart`, which starts a new run under the same key.
- `request_id` makes a retried call return the same answer, so a client that lost the response does not start a second run. The same `request_id` with different parameters is refused.
- The server mints the loop run id. A worker cannot choose it, so state copied from another workspace cannot claim another run's grants.
- A worker checks out the run's definition revision and runs `struo loop work <run>`, which advances the run with the same engine `struo run` uses, checks the run's commit, and keeps the run's state in the server's run store instead of the workspace's.

Two more calls act on a run that exists: `ContinueLoopRun(loop_run_id)` asks the server to advance a waiting run now, and `AnswerLoopStep(loop_run_id, step, answer)` records a person's answer to an `ask_person` step and continues the run. An answer holds until the run waits on that step again, which it does when what the step sees has changed; the server then drops the earlier answer, so the next lease carries only the new one. Both need the same permission as starting one.

The CLI twins are `struo loop start loops/fix-issue --at <commit> --input ...`, `struo loop continue <run>`, and `struo loop answer` with `--run <id>`, which call the configured server. There are no MCP tools for them: running a loop spends model and compute budget, and an agent that wants one can ask a person.

### One run store, one worker at a time

Locally, a run's state lives in the workspace and a file lock keeps two processes apart. A run the server started keeps its state in the server's run store instead, keyed by project, loop, and key, with a lease:

- A worker acquires the lease with a compare-and-set on its epoch before it advances the run, and renews it while it works.
- It writes the run's state back after every step, conditional on the epoch it holds. A worker whose write fails has lost the lease, stops before the next step, and discards what it was doing. It also confirms the lease right before every action's `apply`, since an action changes something outside the repository.
- The credentials a worker uses for the run store and for reading grants are scoped to the run and its epoch and never reach its steps, as RFC 0002 keeps controller credentials out of workers. The next section says how.
- Each invocation's events belong to the epoch its `LoopRunAdvanced` names, and access records carry the epoch in their subject, so the server drops anything a worker sends after it lost the lease.
- When a run waits, its worker writes the state and releases the lease. The server starts a new worker when what the run waits on changes: a grant, an answer, or an event the server receives, such as a pull request review. A run waiting on something the server cannot see stays waiting until someone calls `ContinueLoopRun`.

The worker's calls are `AcquireLoopRun`, which returns the lease, the run's commit, definition revision, inputs, state, and answers; `SaveLoopRun`, which fails with `FAILED_PRECONDITION` once the epoch no longer holds; and `CheckLoopGrant`. These are the stale-attempt rule and lease epochs RFC 0002's acceptance criteria require of a controller. Missed-event convergence, the other criterion, matters only once triggers start runs, which this RFC defers.

### Worker logins

Verb steps at a person's commit run on the worker without a sandbox, as `struo test` does, so anything the worker machine can read, they can read too. If a worker advanced the run with a general credential, a build script could use it to rewrite the run's state, such as which commit a grant covers, or to take the lease. Two tokens keep the run's state out of their reach:

- **A launch token** starts each worker. The server mints it for one run when it starts a worker, and `AcquireLoopRun` accepts it once. The worker runs `struo loop work <run> --launch-token-file <path>`, reads the token, and deletes the file before any step runs. A copy a step finds later is already spent.
- **A worker token** comes back in the lease. It is bound to the run and the new epoch, and `SaveLoopRun`, `CheckLoopGrant`, and the run's event stream accept nothing else: a person's or a machine's general credential is refused with `UNAUTHENTICATED`, and a token from an older epoch with `FAILED_PRECONDITION`. The worker keeps it only in memory. On Linux the worker marks itself undumpable, so processes it starts, which run as the same user, cannot read its memory; on macOS, processes without a debugging entitlement cannot read another process's memory.

`StartLoopRun`, `ContinueLoopRun`, and `AnswerLoopStep` keep using a person's credential and the project's `loops.start` permission; none of them writes run state directly. The tokens do not limit what else a step can reach with the worker machine's own credentials, such as a cache; a server gives workers only what their builds need.

### Run records

A loop run spans several worker invocations, each of which is a run in RFC 0008's sense with its own event stream, `seq`, and finalization. Loop events ride that stream, gated by the server capability `loop_runs.v1`, and carry the loop run id so the server can join every invocation into one record:

| Event | Field | Sent when |
| --- | --- | --- |
| `LoopRunAdvanced` | 100 | An invocation acquires the lease; carries the loop, key, definition revision, epoch, and the commit the run is at |
| `LoopStepStarted` | 101 | A step starts; carries a `StepSubject` and the commit it works on |
| `LoopStepCompleted` | 102 | A step ends; carries its status, the commit it produced, and for verb steps how many actions ran and how many came from the cache |
| `LoopSentBack` | 103 | A `require` sends the run back; carries the step it returns to and the reasons |
| `LoopWaiting` | 104 | The run stops to wait; carries what it waits on: an answer, an observed condition, or a grant |
| `LoopGrantRequested` | 105 | A `granted` condition is pending; carries the request below |
| `LoopGrantObserved` | 106 | The run read a grant and continued; a report only, which the server never treats as a grant |

`StepSubject` is `{ loop_run_id, step, attempt, lease_epoch, action_digest }`, where `action_digest` is set only for an action a verb step ran. RFC 0031 proposes `SecretAccessed` as field 90 with the same subject, so the server attributes every secret read and proxied request to the step and attempt that made it. Actions a verb step runs are reported as ordinary action events; `LoopStepStarted` ties them to the step.

Events never carry prompts, transcripts, diffs, file contents, secret values, or request bodies. Reasons are sent as finding keys and severities; finding titles and messages are text an agent wrote, so events leave them out. The run store is different: it holds the run's full state, including the findings and outputs agents returned, because the next worker needs them to continue.

An invocation that cannot reach the server stops before its next step, since it cannot write the run's state. It keeps retrying delivery of its undelivered events, under its own run id, for a bounded time before it exits. Events it still could not deliver leave a gap in the record, which the server shows as one rather than inventing what happened.

### Grants

A grant is a person's permission for a run to do what a set of steps can do. The file asks for one with a condition:

```python
require(granted("send-code-to-claude", by = "maintainers"))
```

- `name` identifies the grant, and the loop validator requires it to be unique within the loop. `by` names a role on the server; Struo passes it through without interpreting it.
- A `require` with a `granted` condition **guards** the steps after it up to the next `require`. A grant binds to the commit the guarded steps start from and covers the commits they produce, so in the story it covers the agent's commit and the review of it. When a send-back re-enters a guarded step, the steps start from a new commit and need a new grant, unless the file says `granted(..., for_run = True)`, which keeps one grant for the whole run while the definition and the request stay the same.
- While the condition is pending, the run sends `LoopGrantRequested` with what the guarded steps can do, taken from what Struo enforces: each agent's proxy upstreams and egress allowlist, each secret those steps can resolve and the kinds of source it may come from, each action and whether it pushes or merges, and the names of the inputs and earlier steps each agent sees, never their contents. Steps with a `when` are listed as "may run". The request also carries the run, the grant name, the definition revision, and the commit the guarded steps started from, except for `for_run` grants, and its digest covers all of them. Commits produced inside the guarded steps therefore keep the grant.
- The server shows the request to people with the role and records who granted it, when, and the request's digest.
- The run reads the grant from the server before every guarded step, so a revoked grant stops the next one. A grant holds only when its digest matches the request the run would send now.
- A run the server started accepts only grants recorded on the server. The CLI has no call that records a server grant, no MCP tool records any grant, and agents cannot reach run state.
- A run on a person's machine with no server configured accepts a grant given at an interactive terminal with `struo loop grant`, recorded with `local` provenance. Like local approvals in RFC 0028, a local grant only ever unlocks local runs.

A grant differs from a pull request approval, which the forge module's `approved()` observes. An approval says "this change may merge". A grant says "this run may do these things", such as sending code to a model provider or reading a production secret, possibly before anyone has seen a change.

## What lives where

The Rust core gets generic pieces only: the loop events and `StepSubject` in the event client; a run store interface with a local implementation and one backed by the configured server; a primitive that asks the configured server for a grant and binds the answer, wrapped by the prelude's `granted`; `struo loop start`, `struo loop continue`, `struo loop answer --run`, and `struo loop grant`; and the activation record. The server API is part of the infrastructure provider contract, like the cache and the event stream, so any server can implement it. Nothing in Rust names a role, a forge, or a model provider.

## Implementation slice

1. Loop events and `StepSubject` in the event client, behind `loop_runs.v1`.
2. `granted` with local grants, the guard rule, and validation of grant names.
3. The run store interface, the activation record, and an engine that reads a run's definition and its subject from different commits; then `StartLoopRun`, `ContinueLoopRun`, and `AnswerLoopStep` with leases, behind `loop_runs.server.v1`, and their CLI twins.
4. Server grants behind `loop_grants.v1`.

Each step is useful without the next. Triggers that start runs from forge events, such as a new issue, come after, once forge event documents have a Struo-owned schema as RFC 0002 gives `vcs.ref_changed`, and the controller meets missed-event convergence.

## Open questions

- How long does the server keep run records and access records, and can a project shorten it?
- Should a server accept runs at a pull request head as candidates, and what does a person see before granting one?
