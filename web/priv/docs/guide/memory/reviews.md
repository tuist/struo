# Know Whether a Review Still Applies

Know whether a review still applies to the code you are about to merge.

Record a review's findings against the commit it read, and Struo stores what
that review covered: the whole workspace except the source directories of
targets the reviewed one doesn't depend on, as the build graph declares them.
Later, on any commit or in another checkout that imported the records,
`struo query evidence --stale` lists each target and reviewer whose latest
review no longer covers the code, and which files changed when the reviewed
commit is still in your repository. Rebasing or squash merging doesn't lose a
review, because coverage depends on file contents, not on commit history.

Test results don't need this: rerunning the test is the check, and the cache
makes an unchanged one free. A recorded review is the reviewer's claim, labeled
with who says they made it; Struo tracks whether it still applies, not whether
it was right.

## Record a review

A review is a list of findings in the shape lint results use. Each finding has
a `severity` (`error`, `warning`, or `note`) and a `message`, and may have a
`rule_id`, a `location`, and a stable `key` that a later review can repeat for
the same problem:

```json
[
  {
    "severity": "warning",
    "rule_id": "error-handling",
    "message": "pay() ignores ledger failures",
    "location": { "path": "payments/src/lib.rs", "line": 12 },
    "key": "pay-ignores-ledger-errors"
  }
]
```

Record it against the target it reviewed, naming who reached the conclusion:

```sh
struo evidence record \
  --findings review.json \
  --subject payments/payments \
  --concluded-by model:review-bot@3 \
  --model claude-sonnet-5-5
```

```text
recorded 1 finding (open) by model:review-bot about payments/payments at 19eaf8175fbb, excluding 1 directory
```

A review with any `error` or `warning` is `open`; one with only notes, or none,
is `clear`. `--concluded-by` takes `tool`, `model`, or `person`, an identity,
and an optional version. The output of `struo --format json lint` works as the
findings file too, since Struo reads its `findings` array.

### What a review covers

With `--subject`, Struo loads the build graph and leaves out only the input
directories of targets the subject cannot reach. In the example, `search/src`
belongs to an unrelated target, so the review leaves it out. `ledger/src` stays
covered because `payments` depends on `ledger`, and files no target owns, such
as lockfiles and toolchain pins, always count.

Struo reads the same declarations affected-test selection does, and can only
cover more than a target uses, never less. It excludes nothing when a target in
the subject's dependencies searches the workspace for mentions of its inputs.

Loading the graph reads the working tree, so recording with `--subject` needs
the revision to be the checked-out `HEAD` and a working tree with no changes.
Otherwise Struo refuses and names the change. Pass `--whole-tree` to cover the
whole workspace without loading the graph, or omit `--subject` for a review of
the whole workspace.

## Find reviews that went stale

Ask which reviews no longer cover the code at `HEAD`:

```sh
struo query evidence --stale
```

```text
reviews:
  payments/payments by model:review-bot stale open (1 finding, caller) id=01a2943e-8e36-761a-9b4a-1bf704f529a1
      changed: Cargo.lock
```

Struo groups reviews by target and reviewer, and reports each group through its
newest review that still covers the code, or through its newest review when none
does. A review a newer one replaced therefore never shows up on its own, and a
reviewer's new version or model does not start a new group.

Each group is in one of three states:

- `fresh`: the files the review covered are unchanged at the queried commit.
- `stale`: a covered file changed, was added, was removed, or changed its
  permissions. Struo lists up to 100 changed paths when the reviewed commit is
  in your repository.
- `unknown`: Struo could not tell, and says why. A shallow or partial clone may
  be missing objects, a newer review may not be checkable, or an imported
  review's scope may not be checked yet.

`--stale` lists `stale` and `unknown` groups, since an unknown review is never
treated as fresh. Use `--at <revision>` to see every group at another commit,
and add `--all` to list every record with its state instead of grouping:

```sh
struo query evidence --at main
struo query evidence --at HEAD --all
struo query evidence --type findings --status open --concluded-by model:review-bot
```

Grouped output reports `groups_total`, so a short list never means that
everything else is fresh.

## Share reviews from CI

A review bot in CI records its findings in the CI checkout, so a developer's
checkout doesn't have them. Export them as JSON lines in CI and upload the file
as a build artifact:

```sh
struo evidence export --since 2026-12-20T09:00:00Z > reviews.jsonl
```

After pulling, download the file and import it:

```sh
struo evidence import reviews.jsonl --from ci
struo query evidence --stale
```

Import checks each record before storing it. When the reviewed commit is in
your repository, Struo recomputes what the review covered and rejects a record
that does not match. It always rejects a record whose content does not match its
digest. Importing the same file twice is safe.

A review of a pull request stays useful after a squash merge deletes its commits:
on `main`, the review is fresh as long as the files it covered are unchanged.
Only the list of changed files needs the reviewed commit, so a stale review
imported that way reports its changed files as unknown.

An imported review of a target records which directories it left out, and your
checkout cannot confirm those came from the same graph until it loads its own.
The first query from a clean checkout after an import does that once and
remembers the result. Until then, the review reports `unknown` with the reason
`exclusions_unverified`.

## Limits

- Freshness compares commits. Uncommitted edits are not considered.
- `--stale` reports only targets that have a review. It never lists unreviewed
  targets.
- Groups follow the target name. After a target is renamed or deleted, its old
  reviews stay stale, and the new name starts with no reviews.
- `concluded_by` and the creation time are whatever the recorder says, and the
  creation time decides which review is newest. `--stale` is only as trustworthy
  as everyone who can write this checkout's evidence store.
- Every record shows `recorded_by: caller` because a command supplied it.
  Coding agents can read findings through the `struo_query_evidence` MCP tool
  but have no tool to write them.
- Freshness needs the workspace to be in a Git repository and not inside a
  submodule. In a partial clone on Git older than 2.45, which cannot stop Git
  from downloading missing objects, every review reports `unknown`.
