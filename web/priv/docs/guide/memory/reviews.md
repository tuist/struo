# Know Whether a Review Still Applies

A review is worth something only while the code it read is the code you are
about to ship. Struo stores each review with the code it covered, so before you
merge you can ask which reviews no longer apply and which files changed since.

## Why reviews go stale

Say a review bot reads the `payments` package on Monday and leaves one warning,
which the author accepts. On Tuesday a teammate pushes a change to `ledger`,
which `payments` calls, to the same pull request. The review still looks
current, because it is attached to the pull request, not to the code the bot
read.

The usual fix is to dismiss every review on every push. That throws away the
`payments` review when someone edits the unrelated `search` package too, and
with agents reviewing every change, each rerun costs time and money and can give
a different answer.

Struo takes a middle path. It knows from the build graph that `payments` depends
on `ledger` and not on `search`, so:

- a change to `ledger` makes the `payments` review **stale**;
- a change to `search` leaves it **fresh**.

Tests don't need this: rerunning a test is the check, and the cache makes an
unchanged test free. A review can't be rerun to the same answer, so Struo keeps
it and tracks whether it still applies. Struo does not judge whether the review
was right. A recorded review is the reviewer's claim, labeled with who made it.

## Record a review

Write the review's findings as JSON. Each finding has a `severity` (`error`,
`warning`, `note`, or `none`) and a `message`, and can have a `rule_id` and a
`location`:

```json
[
  {
    "severity": "warning",
    "rule_id": "error-handling",
    "message": "pay() ignores ledger failures",
    "location": { "path": "payments/src/lib.rs", "line": 12 }
  }
]
```

`struo --format json lint <target> > /tmp/lint.json` saves findings you can
record too. It exits with an error when it finds problems, so don't chain the
two commands with `&&`.

Record the findings against the target the review read, and say who reached
them. Keep the findings file outside the checkout, or pipe it in with
`--findings -`, since recording needs a clean checkout:

```sh
struo evidence record \
  --findings /tmp/review.json \
  --subject payments/payments \
  --concluded-by model:review-bot@3 \
  --model claude-sonnet-5-5
```

```text
recorded 1 finding (open) by model:review-bot about payments/payments at 19eaf8175fbb, excluding 1 directory
```

`payments/payments` is the target's name: the `payments` target in the
`payments` package. If no target matches, Struo suggests nearby ones. `--model`
records which model the bot used; it is shown with the review but doesn't make
the bot a different reviewer.

A review with any `error` or `warning` is `open`. One with only `note` or `none`
findings, or no findings, is `clear`.

`--concluded-by` names a `tool`, `model`, or `person`, followed by an identity
and an optional version, such as `tool:clippy@0.1.84`, `model:review-bot@3`, or
`person:alice@example.com`. Reviews from different versions of the same reviewer
count as one reviewer.

### What a review covers

A review of a target covers the whole workspace except the source directories of
targets it doesn't depend on. Everything else counts for every review:
lockfiles, toolchain pins, build manifests, READMEs, and CI configuration. In
the example, `search/src` is left out and `ledger/src` stays covered, so a
change to a root README makes every review stale, but a change to `search/src`
doesn't.

When Struo can't tell exactly which files a target reads, it covers more, never
less, and when it falls back to the whole workspace, it says why. A source
directory that a covered symbolic link points into stays covered too.

Struo refuses to record a review of a target that, directly or through a
dependency, reads files outside the workspace, whether through a declared input
or a symbolic link that leaves the workspace or is broken, since it can't tell
when those files change. It names the input. Run the command from a workspace
that contains it, or pass `--whole-tree` to record a review that covers only
this workspace.

Struo reads the build graph from your checkout, so recording with `--subject`
needs a clean checkout of the commit the review read, with no uncommitted or
untracked files. Ignored files are fine. Otherwise it refuses and names a file
that differs. Pass `--whole-tree` to skip the graph and cover the whole
workspace, or leave out `--subject` for a review of the whole workspace.

## Find reviews that went stale

Before merging, ask which reviews no longer cover the code at `HEAD`:

```sh
struo query evidence --stale
```

```text
reviews:
  payments/payments by model:review-bot stale open (1 finding, caller) id=01a2943e-8e36-761a-9b4a-1bf704f529a1
      changed: ledger/src/lib.rs
```

Struo shows one line per target and reviewer: the newest review that still
applies or, if none does, the newest review. `caller` means a command recorded
the review; an imported one also says where it came from.

Each one is in one of three states:

- `fresh`: none of the files the review covered changed.
- `stale`: a covered file changed, was added, or was removed. Struo lists the
  changed files when the reviewed commit is in your repository.
- `unknown`: Struo could not tell, and says why. For example, a review imported
  from CI that Struo hasn't yet checked against your build graph.

`--stale` lists the `stale` and `unknown` ones, since Struo never treats an
unknown review as fresh. To refresh a stale review, run the reviewer again and
record its new findings; the new review replaces the stale one.

`--stale` exits successfully even when it lists reviews. To fail a CI job on a
stale review, run it with `--format json` and check that the list of groups is
empty.

A few more ways to ask:

```sh
struo query evidence --at main
struo query evidence --at HEAD --all
struo query evidence --type findings --status open --concluded-by model:review-bot
```

`--at` reports every reviewed target at another commit, `--all` lists every
review instead of one per target and reviewer, and the last command lists every
open review from one reviewer, without checking whether it still applies; add
`--at HEAD` to check. Struo shows up to 100 target and reviewer lines by default
and says how many it left out when more match than `--limit` allows. `--all` and
`--type findings` show only the newest reviews, up to the limit.

## Share reviews from CI

A review bot in CI records its findings in the CI checkout, so your checkout
doesn't have them. Export them in CI and upload the file as a build artifact:

```sh
struo evidence export --since "$JOB_STARTED_AT" > reviews.jsonl
```

`--since` takes a time, such as when the job started, and exports only reviews
recorded after it.

After pulling, download the file and import it. `--from` is a label shown on
each imported review:

```sh
struo evidence import reviews.jsonl --from ci
struo query evidence --stale
```

Struo checks every record before importing any; if one fails, nothing is
imported. It catches records that were edited by hand or corrupted, and, when
the reviewed commit is in your repository, records whose coverage doesn't match
that commit. A record can't claim to be newer than the moment you imported it.
Importing the same file twice is safe. These checks don't prove who wrote a
record; see Limits.

A review of a pull request survives a rebase or squash merge. Coverage depends
on file contents, not commit history, so on `main` the review stays fresh as
long as the files it covered are unchanged. Without the reviewed commit, Struo
can tell that a review went stale but not which files changed.

An imported review of a target reports `unknown` instead of `fresh` until Struo
checks its coverage against your own build graph. That happens on the next
`struo query evidence --stale` from a clean checkout, and Struo remembers the
result. If your build graph leaves out less than CI's did, the review stays
`unknown`.

## Limits

- Struo compares commits. Uncommitted edits don't make a review stale.
- A review never covers files outside the workspace.
- When a target's sources are a list of files, including the list `glob()`
  returns, every review covers them. Write the pattern itself, such as `srcs =
  ["src/**/*.rs"]`, so reviews of other targets can leave them out.
- Only targets that have a review are listed, so an empty `--stale` list doesn't
  mean every target was reviewed.
- Reviews follow the target name. After a rename, the new name starts with no
  reviews and the old ones stay stale.
- Who reached a review and when are whatever the recorder says, and the time
  decides which review is newest. An imported review counts as no newer than the
  moment you imported it, which can still make it the newest. The results are
  only as trustworthy as everyone who can record reviews in your checkout or
  produce the files you import.
- Coding agents can read reviews through the `struo_query_evidence` MCP tool but
  can't record them.
- The workspace must be in a Git repository and not inside a submodule. In a
  partial clone, Struo needs Git 2.45 or newer; with older Git, recording fails
  and every review reports `unknown`.
