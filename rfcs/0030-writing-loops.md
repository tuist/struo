# Writing loops

Status: draft

A loop file should read as a list of steps a developer would describe out loud: an agent writes the change, Struo tests it, another agent reviews it, and the loop goes back to the writer until everything passes. This RFC replaces the authoring surface of [RFC 0028](0028-agent-loops.md), which exposed its machinery (stages, gates, revisions, freshness) in the file, and says where each step runs and what is cached, including on remote workers. Every rule of RFC 0028 not restated here holds unchanged; "Rules that carry over" lists the ones authors should know about. Security beyond those rules, such as credential vaults and sandbox policy, is designed in RFC 0031, which shares this RFC's trust boundary for remote execution.

## Loops are functions

This section replaces the `steps` list below as the way to write a loop. The list, its conditions, and `else_back_to` stay supported because 4.1.0 released them. Where each step runs and what is cached are the same for both.

A list of steps could not branch on what an agent answered or run a step per task in a plan, and every new need asked for another special word. A loop is now a Starlark function, `loop(run = fix_issue)`, and a step is a call:

- **Control flow is Starlark's.** `for`, `if`, `continue`, `return`, and `fail(reason)` replace `else_back_to`, `max_retries`, `when`, and `on_failure`. Starlark has no `while` and no recursion, and a run makes at most 1,000 calls.
- **A run replays its function.** The run records every call and its outcome. To continue, Struo evaluates the function from the top, answers recorded calls from the record, and stops at the first one without an outcome. The definition is pinned and Starlark is deterministic, so the function makes the same calls. `changed(...)` depends on the commit, so its answer is recorded too.
- **Checks run together.** `build`, `test`, `lint`, and `review` return before they finish. Reading a result, or calling any other step, waits for them.
- **A forgotten `if` is refused.** An action fails while a check of the latest commit has a result the function never read, unless the check is `advisory`. A person who sees the result in `ask_person` counts as reading it.
- **Every question is new.** Each `ask_person` call has its own identity, the step's name and the number of the call, such as `confirm:2`. `LoopWaiting.on` and `AnswerLoopStep.step` carry it, so a server that stores answers under that name needs no change. Answers are yes or no with a note; anything else leaves the question open.
- **The function judges an edit without progress.** Such an edit is not `ok`, and the function's own `for` bounds the attempts, so a loop can hand the work to a person instead of failing.
- **Permissions name agents.** The steps after a permission are unknown, so `permission(name, by, agents)` lists what each agent reaches. Struo reads the grant again before every agent it covers.
- **The definition covers what the function loads.** The digest includes every `.star` file it loads and the built-in helpers, and edits may not touch those files or `.github/**`.

## A loop file

```python
# loops/struo.star
load("loops/harness.star", "amp", "claude")
load("loops/forge.star", "open_pull_request", "merge", "approved_by", "no_requested_changes")

loop(
    name = "fix-issue",
    inputs = {"issue": "loops/schemas/issue.json"},
    key = "issue.number",
    max_retries = 5,
    steps = [
        edit("write", agent = amp(prompt = "loops/write.md")),
        test(affected = True),
        lint("services/payments"),
        review("review", agent = claude(prompt = "loops/review.md"), target = "services/payments"),
        require(passed("test"), passed("lint"), clear("review"), else_back_to = "write"),
        open_pull_request(),
        require(approved_by("maintainers"), no_requested_changes(), else_back_to = "write"),
        merge(),
    ],
)
```

`struo run loops/fix-issue --input issue=@issue.json` starts the run for that issue, or continues it. Only the verb names exist in Struo today; every function above is proposed.

## Steps

| Step | Does |
| --- | --- |
| `edit(name, agent = ...)` | An agent changes the code, and Struo makes the result the new latest commit. `command = [...]` runs a fixed command instead, such as a lockfile update. |
| `review(name, agent = ..., target = None)` | An agent reads the latest commit and returns findings about a target, or about the whole workspace when `target` is omitted. |
| `ask_agent(name, agent = ..., output = schema)` | An agent returns data matching a schema, such as a plan or a diagnosis. It cannot change code. |
| `ask_person(name, question = ..., output = None)` | Asks a person a question and waits for the answer. Forge modules deliver it, such as a pull request comment; locally, `struo loop answer` answers it. With `output = schema` the answer is structured; with the findings schema, a person can reject a plan with a note, which `clear` reads. |
| `build`, `test`, `lint`, or `verb("run", targets)` | Applies a verb to targets at the latest commit, exactly as `struo test` would. `affected = True` selects targets the change can reach; `rerun = True` ignores earlier results and runs again, as a fresh `struo test` does. Targets may come from the loop's inputs with `input("name")`. |
| `require(conditions..., else_back_to = None)` | Decides whether the run continues (see Conditions). |
| An action such as `open_pull_request()` | Changes something outside the repository. Actions come from forge modules, built on the generic `effect(observe, apply)`. |

Agents are values from harness modules, such as `amp(prompt = ...)`, so the harness, prompt, and model are declared together. Every step has a name, unique in the loop. Agent and person steps take the name first; verb steps take their targets first and default their name to the verb, so a second `test` needs `name = ...`. "Findings" everywhere means RFC 0029's findings shape. Every step also takes:

- `when = condition`, or a list of conditions that must all hold, or `any_of(...)`: the step runs only when it holds. It may use `touches`, inputs, and earlier steps with no `edit` between them and the step, so their results are always about the latest commit; the step waits for the steps it names. The step a send-back returns to always runs, ignoring its `when`.
- `sees = [step names]`: hands those steps' outputs, or for a `review` its findings, to an agent, an `ask_person`, or an action as schema-validated data. The step waits for them. An `ask_person` that already has an answer is asked again only when something it sees has changed.

## Conditions

A condition is a value, so a typo fails when the file loads.

| Condition | Holds when |
| --- | --- |
| `passed(step)` | The verb step succeeded at the latest commit, or was skipped |
| `failed(step)` | The verb step failed at the latest commit; never for a skipped step |
| `clear(step, blocking = ["error", "warning"])` | The step's findings have nothing at those severities, or it was skipped. Works for a `review`, and for an `ask_agent` or `ask_person` whose output uses the findings schema. |
| `touches(globs...)` | The change since the run's base touches matching paths |
| `answered(step)` | A person answered the `ask_person` step. Answers belong to the run, not to a commit. |
| Module conditions, such as `approved_by(...)` | The module's `observe` says so about the latest commit |

A `require` first waits for every step since the previous boundary to finish. Then:

- When every condition holds, the run continues.
- When any condition fails, the run goes back to the step `else_back_to` names, an earlier `edit` or `ask_agent`. Without `else_back_to`, the run fails.
- Otherwise a module condition or `answered` is pending, and the run waits until `struo run` continues it. A module condition whose `observe` reports an older commit, such as an approval on a previous pull request head, counts as pending, never as holding or failing.

A verb step that errored or was cancelled, as opposed to failing, reruns up to twice. If it still has no result, the run waits as needing attention. An action Struo refused, such as for egress, needs attention at once. These infrastructure problems never reach an agent as reasons.

## How a run moves

- **There is one latest commit.** A run starts at the commit it was started on. That commit counts as a candidate, not a person's commit, when the range from the base to it contains a commit Struo authored or adopted in any run, or one carrying Struo's authoring trailer, so a run restarted on an agent's branch never treats agent code as trusted. An `edit` that changes something makes a new commit, and it becomes the latest. A person's push to the run's branch also becomes the latest, under RFC 0028's adoption rules. Every other step works on the latest commit, and a condition counts only results produced at it; a cache hit counts.
- **The base is pinned.** When a run is admitted, Struo records its base, the merge base with `base_branch`. `affected` and `touches` use that base until `struo loop rebase` moves it, so a moving `main` never changes which tests a commit selects.
- **Steps between two boundaries run together.** An `edit`, an `ask_person`, a `require`, and an action are boundaries. Steps between two boundaries start together, except that a step waits for the steps its `when` or `sees` names. In the example, `test`, `lint`, and `review` run in parallel.
- **Going back carries the reasons.** When a `require` sends the run back to an `edit` or `ask_agent`, that step receives the loop's inputs, its own previous diff or output, and the reasons for each failed condition: failing tests with bounded logs, lint diagnostics, open findings, and requested changes. Reasons are ordered by step order, then finding key, never by completion order. All of it arrives as schema-validated data that the harness module renders; nothing is spliced into a prompt. Every step after the step sent back to then runs again, and `when` conditions are evaluated again, so a retry that newly touches `auth/` brings in a security review.
- **Retries are bounded.** `max_retries` counts send-backs across all `require`s, so the writer runs at most `max_retries + 1` times. After a send-back, an `edit` that changes nothing or produces a tree it already produced stops the run as not making progress. On the first attempt, an `edit` that changes nothing finishes the run as "nothing to change". A skipped `edit` is neither.
- **Runs end clearly.** A run finishes when it passes its last step. A run with no `require` finishes with the worst result of its verb steps. When a run fails, including by running out of retries, the actions in the loop's `on_failure = [...]` run once and may `sees` the run's last reasons, such as to open an issue that links them. A branch-keyed run that failed starts again when a new commit is adopted.

### Several candidates

`edit(..., candidates = 3)` starts three attempts from the same commit in parallel, each in its own numbered slot. Right after the edit, Struo drops slots that changed nothing or whose tree matches an earlier slot's; the run finishes as "nothing to change" only when every slot is empty. Each remaining slot's commit runs the steps up to the next `require` separately, and the file may put no other boundary between them, so nothing outside the repository happens once per slot. The `require` keeps the candidates whose conditions hold, each condition reading its own slot's results. When several pass, `require(..., pick = ask_agent(...))` runs that agent once, with every passing candidate in slot order, and it returns the winner's number. Without `pick`, the lowest-numbered passing candidate wins. Struo records the choice. After the `require`, step names refer to the winner's steps.

When no candidate passes, the run goes back once, counted as one retry. Every slot starts again from the original commit with its own previous diff and all candidates' reasons, ordered by slot, then step, then finding key. After a send-back, a slot whose tree matches any tree a slot produced earlier in the run is dropped, and the run stops as not making progress only when every slot is dropped.

## Where each step runs

The machine running the loop schedules every step, as it schedules actions for `struo build --remote` today, and keeps run state in `.struo/struo.sqlite` until a hosted controller exists. `struo run --remote` on a loop sends verb steps to remote machines, and agents only where a provider supports sessions; RFC 0028's rule that `--remote` fails on a loop is lifted.

| Step | Locally | With `--remote` |
| --- | --- | --- |
| Verb step at a commit a person made | As `struo test` does today | As `struo test --remote` does today |
| Verb step at a candidate, a commit an agent or command made | In the candidate sandbox | On the candidate placement (below) |
| `edit`, `review`, `ask_agent` | Under the agent sandbox | On a session provider, when one is configured; otherwise locally |
| `require`, `ask_person`, and actions | On the machine running the loop | Never remote |

### Only the loop machine holds credentials

Infrastructure and cache bindings are read from the run's definition revision or from user configuration, never from a candidate. RFC 0028's protected-paths check runs right after an `edit` commits, before any step runs at that commit.

Secrets resolve on the loop machine only, from the sources RFC 0028 lists, including a secret source module for a team's secrets manager. A remote agent never receives a secret: it reaches the loop machine's proxy through its reverse channel, and the proxy adds the credential upstream. Actions at a candidate get no credentials at all, and their allowlisted requests go through a proxy of their own. Every resolution and proxied request leaves an access record naming the run, step, and attempt, and the action when there is one, wherever the step ran, so moving work to remote machines does not create a gap in the audit trail.

A sandboxed step on the loop machine ends only when its processes do. Each step gets a private temporary directory, and after the step exits, whether it passed or failed, Struo ends every process still inside that step's sandbox, including ones that detached from the step. If any survive a few seconds, the step fails, so a background process an agent started cannot outlive its step and keep reading the worktree or the proxy. On a session provider, deleting the session ends every process in it, and the provider must not report deletion until they have ended.

Everything at a candidate runs in the candidate sandbox or on the candidate placement, with no secrets and no host environment beyond what the definition lists:

- **Loading the candidate's graph**, needed for the union of obligations, runs in the candidate sandbox, since it evaluates agent-written Starlark, host probes, and resolvers. Probe results from that load never enter the host's probe cache. This makes each retry slower, and the guide says so.
- **Processes** start from an empty environment plus the non-secret names the definition revision lists, with the values trusted analysis sees, and the toolchain roots the definition lists mounted read-only, so a candidate cannot forward a token by adding it to a target's `env`, and host probes in the sandboxed load return what they return for a person's commit.
- **Keys match.** A candidate commit identical to its base must hit the shared cache for every action; this is an acceptance test of the implementation. A kind whose keys depend on a secret or an unlisted variable misses at candidates, and Struo reports which kind and variable.
- **Placement** ignores what the candidate asks for: every action at a candidate goes to the candidate placement or the local candidate sandbox, whatever a script header or target selects, and `--compute` is refused for candidates.
- **Struo's own work at a candidate** follows the same rule. File actions that read host credentials or host files, such as an `authorization_env` header, are refused, every in-process fetch goes through the candidate allowlist without credentials, and the action list from the sandboxed load is checked as untrusted data. Every cache that load writes, including Git checkouts, fetches, and deferred expansions, stays with the run. RFC 0031 gives the full list.
- **The local candidate sandbox** cannot write Struo's cache directories or the run store and cannot read cache credentials, neither environment variables nor stored sessions or user configuration. Where it cannot be enforced, Struo refuses to run candidate actions.

### Candidate results never reach the shared cache

A verb step at a candidate looks up its actions under the same keys a person's commit would use: first in the shared action cache, then in the run's store. On a miss it executes, and Struo writes the result to the run's store and never publishes it, for every executor. That rule is the guarantee. Defense in depth:

- `[infrastructure.candidate_execution]` names where candidate actions run remotely. It is placement only and stays out of action identity, so lookups still hit trusted results. It must match the trusted execution binding in adapter, account, project, environment, and properties, differing only in credential, and Struo checks that. The credential should be able to write content but not action results. Until a provider offers that scope, the docs say that the guarantee rests on Struo never publishing and on the salt.
- Candidate actions are executed with a per-run `salt` and with `do_not_cache` set, so a service that stores results anyway stores them under keys no trusted request looks up.
- The provider must isolate each action, and on a provider that reuses workers, candidate workers must be disjoint from the trusted pool. Tuist's single-use workers and sandboxes qualify. A generic Remote Execution API service does only when the definition revision's root manifest or user configuration says so. Unlike identity tokens, which only user configuration may set, the root manifest is acceptable here because it is a protected path that a person committed and the run reads from its definition revision.
- A candidate action that needs the network runs only on a provider that declares it enforces egress, by denying it or by routing it through the loop's allowlist.
- When any of these does not hold, Struo refuses the action with a diagnostic rather than running it elsewhere, unless the definition places candidates locally, which in turn requires the local candidate sandbox to be enforceable.
- The run store is read only for verb steps at candidates, never for a commit a person made, even later in the same run.

Candidate outputs still land in the provider's content store. Their bytes count against the run store's disk bound, and logs are mirrored into the run store, not the workspace cache.

### Agents on remote machines

An agent is not an action: it runs for minutes or hours and needs a channel to its model. An agent session therefore reuses the execution provider lifecycle that remote sandboxes follow (create, transfer, execute, retrieve, delete, with the ownership journal), not the Remote Execution API. The harness command is the arguments, the worktree and harness configuration are the inputs, and the worktree is the output. A provider supports sessions when its adapter declares three capabilities:

- a long deadline;
- one reverse channel to a loopback port inside the machine, through which the harness reaches Struo's credential proxy with a token bound to that step and expiring with it, so model keys never leave the loop machine;
- no other egress.

No provider supports sessions today. Remote Execution API services never will, and Tuist's sandboxes need a channel first. Until one does, `--remote` runs verb steps remotely and agents locally. A session counts against its provider's concurrency, and the loop declares how many may run at once. The proxy reserves a fixed local amount per session, and the session's memory estimate goes to the remote budget. The output tree streams back with a size bound. For a remote agent, the fingerprint records the image reference instead of a local harness binary digest.

## What is cached

| Step | Across runs | Within a run |
| --- | --- | --- |
| Verb step at a person's commit | The shared cache, as today | The same |
| Verb step at a candidate | Reads the shared cache, writes only the run's store | Reused by action key, so a retry reruns only actions the new commit changed, plus failed ones, since failures are not cached. `rerun = True` skips both caches. Each step outcome keeps its own result per action; a store entry is only a cache, so concurrent steps or slots never read each other's result through it. |
| `review` and `ask_agent` | Only with `reuse = "across_runs"` | Reused when the full agent fingerprint matches |
| `edit` | Never | An accepted attempt keeps its commit, found by run, step, attempt, and slot. An unfinished one is discarded. |
| `require` and actions | Never; evaluated each time | Actions reconcile with the destination through `observe` |

An agent step is reused only when RFC 0028's agent fingerprint matches. It is keyed by content, not commit ids, since Struo-authored commits carry timestamps. It covers:

- the base and latest trees, and the diff shown, by content digest;
- the run's inputs;
- the prompt and output schema;
- the definition revision;
- the harness module and binary, or for a remote agent its image;
- the requested model;
- everything the step `sees`, with candidates in slot order.

Only records Struo produced count, never a `caller` record from RFC 0029. Within a run, the record that represents a step is chosen by step order, not by clock. `reuse = "across_runs"` applies the same rule to other runs, so it helps only when inputs are identical. Struo never replays an agent's output for different inputs.

The action cache is keyed by content, but some target kinds embed the worktree path in their actions, so every candidate slot of a run uses its own stable path. Because a process left running could edit that path later, and macOS has no process namespace to contain it, Struo kills each step's process group when the step ends and checks that the worktree's tree id matches the commit before each verb step. Actions that push, such as opening a pull request, push from a clone Struo owns, never from a candidate's tree, whose `.lfsconfig` could redirect content. The run's store is shared across slots by action key, and its disk bound covers all of them. When the change merges, the main branch recomputes the affected actions. Nothing in a run's store is ever promoted, as in Bazel's guidance for untrusted presubmits. The run store is deleted when the run finishes or is fenced, and transcripts in CAS stay pinned while evidence links them.

Each `require` and each `when` records what it read, including the state a forge module observed, the commit it reported, and a judge's choice. The run's history therefore explains every decision, and a resumed run decides the same way.

## Rules that carry over

These rules from RFC 0028 hold unchanged:

- The definition revision is pinned for the run's life.
- Verb steps at a candidate check the union of what the base and candidate graphs select, so deleting a test cannot make it pass.
- The protected-paths check covers the loop's files, the root manifest, `.struo/`, and paths that modules declare.
- Merging requires the forge's head to match the verified commit.
- Agent and verb steps reserve memory from the command's resource pool with declared estimates.

A run's key defaults to the current branch when the loop has no `key`, and `base_branch` defaults to the remote's default branch.

## What lives where

Rust gets generic pieces:

- the step kinds and the run rules above;
- conditions, including pending module conditions;
- candidate placement and the run store;
- the session capabilities in the execution provider contract;
- the secret resolver contract and access records;
- fingerprint-based reuse.

Starlark owns everything that names a tool: harness modules such as `amp` and `claude`, forge modules with their actions, conditions, and question delivery, secret source modules such as 1Password or Vault, which an infrastructure entry in the root `struo.star` selects, and tracker adapters.

## Open questions

- Should reviews of agent-produced data, such as a plan from `ask_agent`, have their own freshness, as swamp's software factory gives plans?
- Should `max_retries` be settable per `require`, as swamp's per-stage `maxCycles` is?
- Which session provider comes first: Tuist sandboxes with a reverse channel, or a container host?
