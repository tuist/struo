# Agent loops

Status: proposed

Struo should run agent-assisted engineering work as loops in the same project graph as builds: a review agent reads a commit, Struo tests it, a gate decides, and later an implement agent fixes what the review found. An agent never becomes an action. An agent stage hands the build graph at most a commit, which Struo authors and hashes like any other source change, so the builds and tests around agents keep the action cache. What agents conclude is recorded as evidence with a fingerprint of what it was about, so it stops counting once the commit, prompt, or model changes.

This builds on [RFC 0002](0002-engineering-loops.md), which separates action results from evidence, sketches loop targets, and sets the controller and cache-authority contracts this RFC must not weaken. It settles where loops live, how runs and their results are identified, what the core needs, and the story the docs should tell.

## The story

The docs page should open with this:

> **Know whether your tests and your agent's review still apply to the commit you are about to merge.**
>
> A loop runs checks on a commit and records what each one concluded: test results, an agent's review findings, and later a person's approval. Struo knows which files every build and test declares, so when you commit again it reruns only the tests the change can reach and restores the rest from the cache. A review records which files it covered: everything except code the reviewed target cannot reach. A commit that changes those files makes it stale, and so, once loops record them, does a new prompt or model; the loop then asks for a fresh one. Agents never decide what runs next. The loop does, and the only thing an agent can hand the build is a commit that Struo authors itself and checks more strictly than your own: its build and test results never leave the run, so nothing an agent wrote reaches your shared cache.

The guide then follows the order a developer can try it, locally first:

1. **Reviews that expire.** From a clean checkout, a loop runs the affected tests and a review agent on the current commit, and a gate reports "ready at `<sha>`". Edit a file the reviewed target reaches and commit on the same branch: the review is stale, the gate reopens, and the second run reports how many test actions came from the cache.
2. **Agents propose, Struo checks.** Add an implement stage and a back edge. One round of findings, one fix, and a second round that reruns the agents but reuses every build and test action whose inputs the fix left unchanged.
3. **A person signs off.** Add an approval to the gate.
4. **Running it in CI and starting from an issue**, on its own page with its limits stated, once a durable host exists.

The comparison with swamp belongs in a later section of the page, not in its opening. The loop will not merge a commit whose tests, review, or approval were recorded for an earlier commit. It cannot stop someone from merging on the forge directly; branch protection stays the forge's job.

## Concepts

A **verb** is what you ask of a target, such as `build`, `test`, `run`, or `lint`; it expands into **actions**, the cached commands. Neither changes.

A **loop** is a target of kind `loop`. Its `run` verb expands to no actions. It advances a **run** of the loop as far as it can and stops at a finished, failed, or waiting state. A run is identified by the loop and a key. A loop may declare typed `inputs` and derive its key from them, such as an issue number; a loop without a key is keyed by the current branch, so committing again on the same branch continues the same run, and a detached `HEAD` fails with a diagnostic that asks for a branch or an input. `struo run` passes a loop its inputs with `--input name=value`, where the value may be JSON or `@path` to a JSON file, the `manual` event document and a trigger invocation carry the same typed `input`, and all three are validated against the loop's `inputs` schema. `struo run` flags that do not apply to a loop, such as `--remote`, `--sandbox`, and `--visible`, fail with a structured diagnostic.

A loop has four kinds of stage:

- An **agent stage** asks a harness for structured output against a declared schema. When it changes code, Struo turns its output tree into a commit.
- A **verb stage** applies a verb to targets at a commit, with the same actions and cache lookups as `struo test`.
- A **gate** decides from evidence whether the run continues, goes back to an earlier stage, or waits. Approval by a person is one kind of evidence a gate can require.
- An **effect stage** changes something outside the repository, such as opening a change request or merging.

**Evidence** is the record each stage leaves: outcome, producer, links to logs and diffs in CAS, and a fingerprint of its inputs. Struo already records evidence for actions; loops extend that record with findings, decisions, and agent outputs, which needs a new evidence schema version because today's record requires an action digest and knows only `passed` and `failed`.

## The rules come from the definition, never from an agent

Every run records its **definition revision**: the content digest of the loop definition, the modules it loads, its policies, output schemas, and effect code, taken at the commit it was admitted at when started locally, or from the activated generation when a trigger starts it, as RFC 0002 defines activation. The run reads those files from that revision for its whole life, and a commit an agent stage produces never supplies them. A run also has a **subject revision**, the commit its stages check; on a branch-keyed run the subject follows the branch head, and each new head makes evidence about the old one stale. A new definition revision for the same key, meaning a change to those files rather than any new commit, fences the old run, which fails or needs an explicit restart; the two never run side by side.

- A verb stage's obligations are the union of the targets the base graph and the candidate graph select. A target the base selects that is missing from the candidate, or no longer has the verb, fails. Renaming a test to escape it remains possible, so reviewing test changes stays necessary, as RFC 0002 says.
- A gate fails with a structured diagnostic when a candidate commit, one an agent stage authored or the run adopted, touches protected paths: the loop's own files, the root manifest, `.struo/`, and any paths the loop or its forge module declares, such as CI configuration. Rust knows none of those forge paths. Overriding requires a separate approval that lists the protected paths touched.
- No MCP tool records an approval, and agent stages cannot reach run state. Locally, `struo loop approve` records the OS user with `local` provenance and requires an interactive terminal, but it cannot tell that user apart from another process running as them. Local approvals satisfy local gates only. Every effect requires an approval the forge module observes unless its definition opts out, and merging cannot opt out.

## How a commit moves from an agent to the graph

An agent stage runs under a filesystem sandbox. It sees a private worktree of its base commit with no `.git` and no `.struo/`, can write only there, and cannot see the source repository or `$HOME`; the harness module declares which of its own configuration files Struo projects into the sandbox. Where the sandbox cannot be enforced, the stage refuses to run, as `network = "deny"` does. The diff it should review is a declared input mounted read-only outside the worktree, so the fingerprint covers it and it never lands in a commit. When the stage finishes, Struo snapshots the whole output tree, keeping deletions and executable bits, applies the base revision's ignore rules, keeps the base's gitlinks, cleans large-file content back into pointers, rejects symbolic links that escape the tree and nested repositories, and authors the commit with a fixed parent. That commit is the stage's `revision`.

A **candidate** is a commit an agent stage produced or the run adopted after someone else pushed it. A commit admitted from the developer's clean checkout is not a candidate; its verb stages read and write the shared cache exactly as `struo test` does. Verb stages at a candidate run locally in a Struo-managed worktree. They read the workspace's CAS and action cache but write to a store scoped to the run, because a candidate's build scripts and tests are code no person has accepted yet. Nothing in the run store is promoted to the shared or remote cache, and remote execution is refused for candidates until a provider offers a run-scoped namespace. The run store is deleted when its run finishes or is fenced, and its size counts against a stated disk bound. A second round reuses the first round's results through the run store and everything else through the shared cache. Stage outputs may be referenced only as a verb stage's `at`; the validator rejects them in `target`, `configuration`, or `affected`, so agent output can choose which commit is checked but never what is checked. A run that starts from a local commit requires a clean checkout, as RFC 0002 requires of authoritative runs, and otherwise fails with a diagnostic that names the dirty paths. Its `affected` base is the merge base with the loop's `base_branch`, which defaults to the remote's default branch.

Every agent stage gets its model credential only through a Struo-held proxy. Code-changing agent stages and stages whose inputs include untrusted text, such as issue bodies, also get network access only to an allowlist, which needs a generic egress primitive beside today's `unrestricted`, `deny`, and `bind-only`. The allowlist bounds direct egress only; a hosted harness whose provider fetches URLs server-side can still send repository content out. The proxy resolves the credential as a `secret(...)` with the sources RFC 0031 defines: the environment, a command, a file, per-machine user configuration, or a secret source module in Starlark, such as one for a secrets manager the workspace already uses, selected by an infrastructure entry in the root `struo.star`. Every source resolves through one generic resolver contract, so Rust names no secrets service. The harness module declares the upstream host and the header that carries the credential, so Rust encodes no provider's auth scheme either.

Every secret resolution and every request through a proxy leaves an **access record**, attributed to the run, the stage, and the attempt, and to the action when a verb stage at a candidate runs one, since each such action gets its own proxy and a proxy token that carries no credential. A resolution records the secret's name, its source kind, and the stage or harness it was resolved for; a request records the upstream or host, method, the path for upstreams without its query string, status, and byte counts. No record holds a value, a body, or a query string. Access records are kept with the run, outlive its run store, count against the run's stated disk bound, and are deleted with the run's history, and are listed by `struo query loop-audit` and its MCP twin, so a person can answer "which stage read the forge token, and what did it send?" after the run ends. Before any effect, Struo runs the secret scanner the forge module declares over the commit and the stage outputs it publishes. Transcripts are stored in CAS as private artifacts. Findings from one agent reach another only as schema-validated data, never spliced into a prompt.

## Identity, freshness, and recovery

| Record | Identity | Reused when | Stale when |
| --- | --- | --- | --- |
| Run | Loop target and key; the definition revision is recorded on it | Resumed by key | A new definition revision fences it |
| Verb stage | Action digests, unchanged | Same declared inputs; results at candidates only within the run | A declared input changes |
| Agent stage | Run, stage, and attempt, with lease epoch and fingerprint | Only to resume the same run | Any fingerprint field changes |
| Gate decision | Run, stage, revision, and the evidence it read | Never; re-evaluated on every advance | Any evidence it read goes stale |
| Approval | Person, provenance, revision, and the evidence shown | Within the run while the revision holds | The revision changes |
| Effect | Run, stage, and destination, written at the destination | Reconciled with the destination before any action | Not applicable |

An agent stage's fingerprint covers its base revision, the declared diff, the run's inputs at admission, the policy file, the output schema, the definition revision, the harness module and binary digests, the requested model string, and a content digest of each piece of evidence it read: its outcome and outputs, without record ids or timestamps, so a cache hit that writes a new record does not make agents rerun. The model the provider actually served is recorded as producer metadata, not fingerprinted. A harness that cannot pin a model marks its evidence `model_unpinned`, and a gate can refuse it.

Recovery follows RFC 0002's attempt rules:

- Every attempt gets a lease epoch. Only the current epoch's outcome is accepted; resuming kills the old harness and discards its worktree.
- An effect writes its intent before acting and records its operation id at the destination, for example as a marker in the change request, so two machines running the same run reconcile there. A Starlark effect provides `observe`, which returns the destination's current state, and `apply`, which Struo calls only when that state differs from the intended one. Opening a change request is therefore an upsert: the second cycle pushes the new revision to the change request the first cycle opened. When `observe` cannot tell what happened, the run waits as `needs_attention` instead of retrying.
- Merging requires the change request's head to be the verified revision, enforced by the forge's head-matching merge, and requires either the forge's "up to date with base" protection or a merge queue that tests the merge result. The forge module declares which one it relies on; without either, the base condition is best effort and the docs must say so.
- When the observed head of the work ref differs from the revision the run produced, all evidence about the old revision goes stale. The run adopts the new head only when the forge module reports who pushed it and the head passes the protected-paths gate; otherwise it fails.
- Two accepted attempts of the same implement stage that produce the same tree mean the loop is not making progress; together with `max_cycles`, that stops it.

## Where things run

The first version keeps run state in `.struo/struo.sqlite` and runs locally or inside one CI job, as RFC 0002's trigger experiment does. A human approval that takes days needs a host that keeps the run, and that host is the native controller RFC 0002 leaves to a separate product decision; until then, starting from an issue and merging stay out of the guide. Triggers start loops with the `manual` event and an input; an `issue.opened` event comes with the controller.

The loop engine holds no memory reservation while it waits. Each agent and verb stage reserves from the command's single resource pool with a declared estimate; harness modules declare realistic estimates rather than the 250 mebibyte default.

## What lives where

The Rust core gets only generic pieces: the `loop` engine; extended evidence with freshness and query filters by run, stage, staleness, and producer; the uncached evidence-producing action; the agent filesystem sandbox; the run-scoped cache store; the egress allowlist; the credential proxy; the secret resolver contract and access records; effect operations with `observe` and `apply`; run state; and a deterministic Markdown summary of a run for change request bodies. Starlark owns everything that names a tool: harness modules for Amp, Claude Code, or Codex, including their proxy settings; forge modules for GitHub or GitLab, including their protected paths and merge guarantees; secret source modules for services such as 1Password or Vault; and tracker adapters.

## Sketch

Every name except `load` and the verbs is proposed. Stages are Starlark values, so references are checked when the file loads.

```python
# loops/struo.star
load("loops/harness.star", "agent")
load("loops/forge.star", "open_change", "merge_change")

implement = agent_stage(
    "implement",
    run = agent(harness = "amp", policy = "loops/policies/implement.md"),
    output = "loops/schemas/change.json",
    changes_code = True,
)
verify = verb_stage("verify", at = implement.revision, affected = True, verb = "test")
lint = verb_stage("lint", at = implement.revision, target = "checks/lint", verb = "lint")
review = agent_stage(
    "review",
    after = [implement],
    run = agent(harness = "claude-code", policy = "loops/policies/review.md"),
    output = "loops/schemas/findings.json",
)
ready = gate(
    "ready",
    requires = [passed(verify), passed(lint), findings_clear(review)],
    fresh_at = implement.revision,
    otherwise = implement,
)
propose = effect_stage("propose", after = [ready], run = open_change(implement.revision))
approved = gate("approved", requires = [approved_by_maintainer(fresh_at = implement.revision)])
merge = effect_stage("merge", after = [propose, approved], run = merge_change(implement.revision))

loop(
    name = "issue-to-merge",
    inputs = {"work_item": "loops/schemas/work_item.json"},
    key = "work_item.id",
    base_branch = "main",
    max_cycles = 5,
    stages = [implement, verify, lint, review, ready, propose, approved, merge],
)
```

The first guide page's loop drops `implement`, `propose`, and `merge`: `verify` and `review` at the current commit and one gate, keyed by branch, run with `struo run loops/review`.

## Relationship to swamp

Swamp is general automation for agents. Struo should take the part of that role that concerns engineering work on a repository and leave general automation alone, as RFC 0002's non-goals say. The closest swamp piece is the `@swamp/software-factory` extension, whose stages, gates, evidence, human approvals, and cycle limit this design follows.

| Swamp | Struo |
| --- | --- |
| `@swamp/software-factory` stages, gates, evidence, `maxCycles` | Loop, gate, evidence, `max_cycles` (planned) |
| Behavior type and definition | Target kind and target |
| Method | No equivalent; verbs are a fixed small set, and a kind's actions do the work |
| Workflow (a DAG of steps) | Loop (planned), which can also go back to an earlier stage |
| `manual_approval` and `assert` steps | Gate (planned) |
| Versioned data and data queries | Evidence; filters by run, stage, and staleness are planned |
| Reports | Run summary (planned) |
| Schedule and webhook triggers, `serve` | `trigger(...)` evaluated by your CI adapter; no hosted receiver |
| Workers | None yet; remote execution for candidates needs a run-scoped remote namespace |
| The `swamp` skill | Struo's MCP tools and harness guide |
| Vaults | None; effect credentials come from the CI environment by logical name and are never recorded |
| Extensions registry | None |

Credential separation follows GitHub Agentic Workflows' safe outputs and is not a differentiator. Dependency-aware freshness is.

## Implementation slice

1. Extend evidence with findings, decisions, content-digest fingerprints, freshness, and query filters.
2. Add the `loop` kind with verb stages and gates, run keys, typed inputs, and local run state.
3. Add review-only agent stages with one harness module, the filesystem sandbox, and the credential proxy. This is the "reviews that expire" page.
4. Add code-changing agent stages, Struo-authored commits, the run-scoped cache store, the protected-paths gate, and the egress allowlist.
5. Add approvals with provenance.
6. Add effect stages with operation identity, `observe`, and `apply`, starting with opening a change request.
7. Revisit triggers and an `issue.opened` event once a durable host is decided.

Each step is useful without the next.

## Open questions

- Which host keeps a run that waits days for an approval: RFC 0002's native controller, or a smaller hosted run store?
- Should the egress allowlist be a host list or a URL prefix list, and how is it enforced on macOS?
- Does the action cache hit across worktree paths for every target kind, or do some kinds need relocatable outputs first? The first guide page should use a kind known to hit.
