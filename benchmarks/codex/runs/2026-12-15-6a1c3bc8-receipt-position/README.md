# Preserving watcher history during output reconciliation

The affected Codex local-cache restore fell from a median 13.218239 s to 7.510334 s across six alternating pairs, a 43.18% reduction. The fix prevents output reconciliation from erasing the saved watcher position and forcing a walk of 3,555 cached actions. This unpublished diagnostic forces that branch; it does not measure how often users encounter it or establish a semantic-edit speedup over Cargo.

## The output check discarded valid source history

A receipt can accept an output change when its contents still match the recorded digest. If the output's metadata has not settled, the checker hashes the contents and refreshes the cached fingerprint. Before the fix, this reader opened the digest cache with an empty outgoing watcher position. Dropping the dirty cache then persisted a null position, even though the reader had not changed the source entries. The next graph build treated source history as unavailable and discarded reusable target outcomes.

The output-reconciliation reader now retains the position loaded with those entries. Normal build analysis still starts without an outgoing position and must publish one after validation. The fix neither advances an old position nor invents history when none exists.

## Both executables restore the same root Codex binary

The workload is OpenAI's root `codex` CLI at revision `6837a0f91427b6e31a8b360befacdab0552bbc36`. Its artifact contains 1,939,405,088 bytes. The prepared workspace, Rust 1.99.1, mold flags, compiler state and local caches come from the [matched-mold experiment](../2026-12-15-6a1c3bc8-mold-incremental/README.md). Workload storage uses physical ext4 on a 16-CPU Linux orb with about 31 GiB RAM. No compilation or profiling ran during the matrix.

Both source-built release executables use Rust 1.100.1 and Struo revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus their retained patches. The baseline already includes streaming restoration. The patches differ only in the digest-cache reader and its regression test; [source-difference.txt](source-difference.txt) records that comparison.

| Executable | SHA-256 |
| --- | --- |
| Baseline | `36136455b126acf7faf22061ba5de321b74c7fe22ff7b644457d06e211f2ac6c` |
| Patched | `85f5fc422a2a6d08f54399b307684c1c3a5f9e275cc6b0bd5a79256a28bb03b3` |

The driver alternates order within six pairs and keeps executable-specific deferred-graph snapshots. Each trial moves old receipts aside and primes a new receipt outside measurement. It then sets the root output's mtime 60 seconds ahead without changing its bytes and allows 250 ms for the watcher event. The future timestamp forces content verification through the unsettled-metadata safeguard. The driver runs the receipt fast path, removes only the root artifact, and times its restoration. Hash checks and safety-backup restoration run outside the CLI timer. Filesystem caches stay warm.

The scripts require the preceding experiment's prepared workspace and metadata paths. They are diagnostic replays, not fresh-checkout runners. To reproduce, prepare those paths, build the two exact source snapshots, place the retained `reproduce.py` at `.amp/in/orb-backup/reproduce-receipt-position.py`, and run a copy of `compare.py` from the Struo repository root with a new results destination. Do not execute it in this retained evidence directory.

## The restore avoids 3,554 action visits

| Route | n | Restore median | Restore range | Declared action visits per restore | Graph-validation median |
| --- | ---: | ---: | ---: | ---: | ---: |
| Baseline | 6 | 13.218239 s | 12.591049–13.344870 s | 3,555 | 1,381.5 ms |
| Preserved watcher position | 6 | 7.510334 s | 7.248978–8.596662 s | 1 | 87.5 ms |

The patched/baseline ratio of medians is 0.568180. The median within-pair ratio is 0.573389; all six pairs favor the fix. The graph-validation timer measures one internal phase, while the restore timer measures the CLI invocation. The receipt checks themselves have medians of 0.873520 s before and 0.866496 s after: the fix removes subsequent graph work, while retaining output content verification.

## The checks retain conservative invalidation

All 36 invocations completed and matched the original artifact hash. All 12 timed restores reported cache hits for their declared actions, with no declared-action misses. Each baseline receipt check erased the saved position; each patched check preserved it unchanged. The six baseline restores logged unavailable source history. None of the patched restores did. The CLI source remained byte-identical throughout the trials, and the final artifact printed `codex-cli 0.0.0`.

The cache, receipt and target-outcome suites passed 48 tests. The new regression covers known and absent positions, timestamp-uncertain output verification, changed contents and missing outputs. Existing checks retain analysis-session position invalidation and receipt rejection for changed sources or unavailable source history. These tests and artifact checks do not run Codex's test suite or prove full semantic equivalence.

An automatic collection started at the end of the sixth patched restore and finished before the following baseline primer. It removed 45 entries, reducing the local cache from 4,647,321,663 to 3,234,208,976 bytes under the configured 4 GiB cap. The raw archive keeps both the initially captured partial collector log and its completed log. No following timed action missed. The first audit assumed one session log per invocation and rejected this extra collector log; the corrected audit selects the build session and preserves the collector evidence. No timing sample was removed or rerun.

## These numbers apply to the forced fallback path

The archive retains two earlier diagnostic sequences that did not reproduce lost history, followed by the deterministic baseline reproduction. The ordinary sequences do not establish a fallback rate. Six observations per route support this branch comparison, not tail-latency claims, general local-edit gains, cold-build performance or a new Cargo comparison. Genuine missing watcher history still requires conservative validation. The previous Cargo edit gap remains unremeasured by this experiment.

## Evidence and regeneration

- [Metadata](meta.json), [workload and host](workload-meta.json), [baseline source](baseline-source.patch), [patched source](patched-source.patch), [source compiler](source-compiler.txt) and [build command](build.sh).
- [All observations](samples.jsonl), [summary](summary.json), [log audit](verification.json), [final artifact check](final-artifact-check.json), [driver](compare.py), [per-trial runner](reproduce.py) and [driver log](driver.log).
- [Raw archive](raw.tar.gz), including session logs, receipt seeds, executable-specific graph snapshots, initial diagnostics and the incomplete first audit; [checksums](checksums.sha256) and [retention script](retain.sh).
- [Digest-cache tests](cache-tests.log), [receipt tests](receipt-tests.log), [target-outcome tests](outcome-tests.log) and [release build](build.log).

Run `python3 summarize.py .` to regenerate the summary and its observation assertions. Extract the raw archive outside this directory and run `python3 audit.py /path/to/codex-receipt-position-comparison` to regenerate the log audit.
