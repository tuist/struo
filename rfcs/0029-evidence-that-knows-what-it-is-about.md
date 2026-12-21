# Evidence that knows what it is about

Status: proposed

Evidence should record what each review or finding was about, so Struo can answer "does this still hold for the commit in front of me?" For test results the action cache already answers that question: run the verb, and an unchanged test is a cache hit. This is the first step of [RFC 0028](0028-agent-loops.md). It is useful before loops exist: a review bot or CI script records its findings against a commit, and anyone with the records can later ask which reviews no longer cover the code they have.

## The story

The guide page should open with this:

> **Know whether a review still applies to the code you are about to merge.**
>
> Record a review's findings against the commit it read, and Struo stores what that review covered: the whole workspace except the source directories of targets the reviewed one doesn't depend on, as the build graph declares them. Later, on any commit or in another checkout that imported the records, `struo query evidence --stale` lists each target and reviewer whose latest review no longer covers the code, and which files changed when the reviewed commit is still in your repository. Rebasing or squash merging doesn't lose a review, because coverage depends on file contents, not on commit history. Test results don't need this: rerunning the test is the check, and the cache makes an unchanged one free. A recorded review is the reviewer's claim, labeled with who says they made it; Struo tracks whether it still applies, not whether it was right.

## What evidence records today

Every record is an action result in `evidence_records`. It requires an action digest, its status is `passed` or `failed`, and its id hashes the subject, action, cache state, exit code, and creation time. Nothing records findings, who reached a conclusion, or whether a conclusion still applies to the current code.

This RFC leaves action results, their table, their write path, and their JSON shape unchanged. Findings live in a new `evidence_findings` table. `struo query evidence` keeps returning only action results by default, and returns findings when asked for them (see Querying).

## Findings records

A findings record has:

| Field | Meaning |
| --- | --- |
| `id` | A UUIDv7 naming this record. |
| `type` | `findings`. Action results report the same value in their existing `kind` field, `action_result`, and `--type` filters on both. |
| `subject` | The target the findings are about, such as `payments`, or none for a review of the whole workspace. |
| `status` | Computed by Struo, never supplied: `open` when any finding has severity `error` or `warning`, otherwise `clear`. |
| `findings` | The findings, in the finding shape of `struo.lint_results.v1`: severity, rule, message, optional paths and line ranges, and an optional stable `key` so a later record can say which findings were fixed. |
| `concluded_by` | Who says they reached the conclusion: kind (`tool`, `model`, or `person`), identity, version, and for models the requested model string and, when known, the served model. Records are grouped by kind and identity; version and model strings are shown but do not split groups. |
| `recorded_by` | `struo` when Struo itself produced the record, `caller` when a command supplied it. Every record in this step is `caller`. |
| `about` | What the conclusion covers (next section). |
| `revision` | The commit the findings were made against. |
| `workspace_prefix` | The workspace root's path inside the repository, from `git rev-parse --show-prefix`. |
| `content_digest` | A digest of what was concluded (below). |
| `imported_from` | For imported records, the label the importer gave. It names where the importer says the file came from and is not verified. |
| `created_at_unix_ms` | When the record was written. |

A record is at most 256 kibibytes, stored inline in SQLite. Larger bodies are rejected with a diagnostic that says so.

`content_digest` is computed over the RFC 8785 canonical JSON of `type`, `subject`, `status`, `findings`, `about`, and `concluded_by` without the served model. Findings are sorted by key, then the first path, first line, and message, with ties broken by each finding's canonical bytes. The digest leaves out `revision`, `recorded_by`, `id`, timestamps, and `imported_from`, so two records that concluded the same thing about the same content share it, even across a rebase. Later steps rely on that so that an unchanged conclusion never looks like new information.

## What a record is about

`about` has three parts:

- `excluded`: a sorted list of workspace-relative directories the review does not cover, each with the target whose source root it is. Empty for a review of the whole workspace.
- `root`: the Git tree id of the workspace root at `revision`, with the object format, `sha1` or `sha256`.
- `covered`: a pruned Merkle digest of the workspace tree at `revision` outside the excluded directories, with the object format.

`excluded` is normalized so no entry lies inside another, and holds only UTF-8 paths; a directory whose name is not UTF-8 is never excluded. `covered` hashes raw entry names as Git stores them. It digests, sorted by name, the direct entries of the workspace root and of every directory above an excluded path. Each entry contributes its name, mode, and object id, except that a directory above an excluded path contributes its own pruned digest instead, and an excluded directory contributes only its name and whether it is a tree. Each of the three kinds of entry carries its own tag, so `covered` determines `excluded` and two exclusion sets never share a digest. Recomputing it reads only those few directories, in one `git cat-file --batch` call, however large the repository is.

Struo always computes `root` and `covered` itself from the revision and `excluded`. Callers never supply them, and import recomputes them when it can, so a record covers everything outside its exclusions by construction. Because modes count, a permission change or a file swapped for a symlink makes a review stale. Because unexcluded directories contribute their tree ids, a file added anywhere outside the exclusions does too, and so does replacing an excluded directory with a file.

### Choosing exclusions

With no subject, or with `--whole-tree`, `excluded` is empty. With a target as the subject, Struo computes the subject's dependency closure as affected-test selection does: every dependency edge, including named roles, tool and code generation dependencies, and resolver-declared edges. It then excludes a directory only when all of these hold:

- it is the literal root, the part before the first glob character, of an input pattern of a target outside the closure;
- no input pattern of a target inside the closure has a root at it, above it, or below it;
- no workspace graph input, such as a Starlark module, the root manifest, or a resolver's manifest, lies under it.

Input patterns include every family affected-test selection reads: sources, extra sources, build script data, and provider-declared inputs, ignoring resolver narrowing and exclude patterns. Before anything else, Struo refuses to record when an input pattern of any target in the closure, never an exclude pattern, has no workspace-relative form, or when a tracked symbolic link under a closure root leaves the workspace or resolves nowhere; the refusal holds whatever else the closure declares. Struo excludes nothing when the closure declares content mentions, which affected-test selection searches for across the workspace, or when a provider in the closure fails to report its inputs. The refusal's diagnostic names the pattern or link and suggests a workspace that contains it or `--whole-tree`, because no exclusion set can cover files outside the workspace. A candidate directory is kept when a tracked symbolic link outside it resolves, in the clean working tree, into or above it, since Git hashes only the link's text. Roots are compared without regard to case, so a case-insensitive file system never drops a subject's own directory.

Exclusion is therefore sound with respect to declared inputs, the same guarantee affected-test selection gives, and it can only cover more than a target uses. Files no target owns, such as lockfiles, toolchain pins, and project modules, always count. The rule relies on one invariant: any change that alters the subject's closure touches a covered file, such as a manifest or module. Tests of the exclusion rule cover a closure glob rooted above an unrelated target, a tool dependency, and a resolver-declared edge.

The exclusions come from the graph as loaded when recording, which can depend on host resolvers; every output shows `excluded` so it can be audited. Freshness of a record whose exclusions Struo derived or already checked never loads the graph; only checking imported exclusions does, once (see Querying). Deriving exclusions requires `revision` to be `HEAD`, a working tree with nothing modified or untracked under `git status --porcelain --untracked-files=all`, and no `skip-worktree` or `assume-unchanged` entries in `git ls-files -v`. Struo checks that `HEAD` has not moved after the graph loads. Otherwise recording fails with a diagnostic that suggests checking out the revision or passing `--whole-tree`. When `excluded` would push the record past the size cap, Struo records the whole tree instead and says so.

This refines RFC 0028's story, which now says the same: a target's review stays fresh across commits that touch only code the target cannot reach.

Recording is refused when the workspace is not in a Git repository, when the revision does not exist, or when the workspace root lies inside a submodule. A submodule elsewhere in the tree is fine, because moving it changes its gitlink entry. A subject that names no target fails with the nearest valid targets.

## Freshness

For a findings record, Struo compares `about` at a query revision:

| Case | Result |
| --- | --- |
| `root` matches, or `covered` recomputed at the query revision matches | `fresh` |
| `covered` differs, including when a directory above an excluded path no longer exists | `stale`, with the changed files |
| The query revision or an object it needs is missing, as in a shallow or partial clone | `unknown`, with the reason |

Unknown is never treated as fresh. Freshness never needs the record's own revision: it compares the stored `covered` with `covered` recomputed at the query revision. A review made on commits that a rebase or squash merge later discarded stays fresh as long as the content it covered is unchanged. Struo memoizes the recompute by query revision and the digest of `excluded`, so records at many revisions with the same exclusions share one computation.

Changed files come from `git diff-tree -r --no-renames --name-only` between the record's revision and the query revision, streamed and filtered against the excluded paths by Struo, stopping at 100 files with a note that more exist. When the record's revision is missing, a stale record reports its changed files as unknown.

Every `git` process runs with `GIT_NO_LAZY_FETCH=1`, so a partial clone never downloads objects to answer a query. Git older than 2.45 ignores that variable, so Struo checks the Git version once per query and, on older versions, reports `unknown` in a partial clone, detected through `extensions.partialClone` or a promisor remote. Freshness covers commits only; uncommitted edits are not considered, and the docs say so.

## Recording

`struo evidence record` writes a findings record from a JSON file of findings, with `--subject` (optional), `--revision` (default `HEAD`), `--concluded-by`, and `--whole-tree`. It sets `recorded_by` to `caller`.

There is no MCP tool for writing in this step. Agents read evidence through `struo_query_evidence`, and the harness guide says that recorded findings are claims and must never be recorded to satisfy a check.

Writing gets its own `struo evidence` command rather than a `struo edit` subcommand because it writes the evidence store, not manifests, and `struo edit` is the manifest editor that MCP tools mirror.

## Sharing

`struo evidence export --since <time>` streams findings records created after a time as JSON lines. `struo evidence import --from <label>` reads them back:

- Each line is read with a size cap before parsing.
- Import rejects a record whose `workspace_prefix` or object format differs from this checkout's.
- It rejects an `excluded` list that is not normalized. When the record's revision is present locally, it also rejects an entry that is not a directory at that revision. Whether an entry holds a graph input is checked at query time, when Struo compares the exclusions with those its own graph derives.
- It recomputes `root` and `covered` from `excluded` at the record's revision and rejects the record on any mismatch. When the revision is missing locally, it stores the record with those values shown as `about: reported`, and verifies them if the revision arrives later.
- It recomputes `status` and `content_digest` and rejects a mismatch.
- It cannot verify that the excluded directories belonged to unrelated targets, so a non-empty `excluded` on an imported record shows as `exclusions: reported` (see Querying for how such records count).
- It sets `recorded_by` to `caller` and `imported_from` to the label, and lowers `created_at_unix_ms` to the import time when the record claims a later one, so an import cannot win "newest" by claiming the future.
- It stores every record in one transaction, so a refused record leaves the store unchanged.
- It skips records whose `id` already exists with the same `content_digest`, and rejects an existing `id` with a different one, so importing the same file twice is safe.

This is how a CI bot's reviews reach a developer's checkout. The guide shows both sides: CI records and exports its reviews and uploads the file as a build artifact, and the developer downloads and imports it after pulling.

## Querying

`struo query evidence` gains `--type`, `--status`, `--concluded-by`, `--at`, `--stale`, and `--all`. Its existing positional subject filters findings by their target too. Without `--type`, `--at`, or `--stale`, it returns action results only, as today. `--status` takes the values of the chosen type and rejects others with a diagnostic.

`--at <revision>` adds freshness to findings records. `--stale` implies `--at HEAD` when `--at` is absent. Both group findings records by subject and by `concluded_by` kind and identity, and represent each group by its newest fresh record, or by its newest record when none is fresh, so a query never picks an older `clear` record over a newer `open` one about the same content. `--stale` lists the groups whose representative is `stale` or `unknown`. A record's revision need not be an ancestor of `--at`, so reviews survive rebases, squash merges, and cherry-picks. `--all` lists every record with its freshness instead.

A record with `exclusions: reported` represents its group as fresh only when its exclusions are a subset of those Struo derives for the subject at the query revision, which requires the query revision to be a clean `HEAD` as for recording. When the tree is not clean, Struo does not load the graph and the record counts as `unknown` for grouping, with the reason `exclusions_unverified`. Struo runs this check only when the record's `covered` equals `covered` recomputed at the query revision, since a stale record is stale either way, and derives the exclusions at most once per subject per query, within the command's memory budget. A successful check is stored per subject and `covered`, so it applies to every record with that pair. Later queries at any revision where `covered` still matches reuse it on any working tree without loading the graph, because a matching `covered` means every manifest and module the graph reads is unchanged, and `covered` encodes the excluded directory names. A developer who imports CI records therefore needs one query from a clean checkout after each import that brings new reviewed content, usually right after pulling.

If any record newer than the group's newest fresh record is `unknown`, the group reports `unknown` with the reason `newer_unverified` and names both records, so a review that could not be checked never hides behind an older one that could.

Struo selects the matching groups in SQL, filtering by type, subject, status, and identity, and applies the output limit to groups: 100 for the CLI and 5 for MCP as today. Within a group it scans records newest first and stops at the first fresh record, sharing the `covered` computation between records with the same exclusions. A group that reaches its scan cap without one reports `unknown` with the reason `scan_cap`. Every output reports `groups_total`, so a short result is never read as "everything else is fresh", and shows `recorded_by`, `imported_from`, and the representative record, including any `about: reported` label on it, beside `concluded_by`. `struo_query_evidence` takes the same arguments.

The docs state these limits:

- `--stale` reports only targets that have a review and never lists unreviewed ones.
- Groups follow the subject name, so after a target is renamed or deleted its old group stays stale until retention exists, and the new name starts with no reviews.
- `concluded_by` and the creation time are whatever the recorder says, and the creation time decides which record is newest, so `--stale` is only as trustworthy as everyone who can write to this checkout's evidence store. Importing a file extends that trust to whoever produced it: an imported record is dated no later than its import, but can still be newer than every local record from the same reviewer, and its output line names the import label.

No gate in this step reads findings. When RFC 0028's gates arrive, they accept only records Struo produced in the same run; a `caller` record never satisfies a gate.

## Storage

`evidence_findings` is a new table and its indexes are created `if not exists` by their own migration, with indexes on `(type, created_at_unix_ms)`, `(subject, created_at_unix_ms)`, and `content_digest`.

## Out of scope

Decisions and approvals, `value` components, evidence that reads other evidence, run and stage context, `supersedes`, attachments such as transcripts, retention, and anything that runs agents. Each arrives with the RFC 0028 step that first reads it.

## Open questions

- Should `--at` accept the working tree as a pseudo-revision, so a developer mid-edit can see which reviews their uncommitted changes would invalidate?
- Should records travel in Git notes, so `git fetch` shares them without CI artifacts?
- What retention bound fits a bot that reviews every push: a cap per subject and identity, or an age?
