# Inherited-input traversal: rejected optimization diagnostic

The completed [Cargo/incremental](../2026-12-15-6a1c3bc8-paired-incremental/README.md) and [Cargo/stateless](../2026-12-15-6a1c3bc8-paired-stateless/README.md) comparisons prompted a separate CPU profile. The baseline profile attributed 28.75% of sampled CPU to the visited-layer hash set and another 12.13% to `InputLayers::flatten_borrowed` itself. These are CPU sample shares, not wall-time percentages.

The candidate reused a single inherited layer when a target added no inputs, avoiding an empty wrapper. It passed the five existing input-layer tests, including randomized DAG precedence and a 300,000-layer flatten/drop case. The scratch validation imported the production module and the real `struo-cache-core::Digest` type under the `struo-cas` crate alias, with an equivalent `AvailableInput` carrier. It did not run the full CLI test suite. A release build also succeeded.

The candidate did not establish a performance improvement. Its warmed profile still attributed 30.81% of CPU samples to visited-layer insertion and 16.02% to flattening. The candidate was removed from the working source; [source.patch](source.patch) retains what the diagnostic executable contained.

## Preparation prevented a valid paired comparison

The attempted driver removes only the root build receipt, expecting a graph-validation run with a cached root artifact. Baseline preparation completed in 4.014006 s. Candidate preparation instead rebuilt dependencies and the root in 437.666279 s, returning a root cache miss with a different action key. The driver rejected that run before collecting paired samples. [driver.log](driver.log) retains the assertion and output; [samples.jsonl](samples.jsonl) contains preparation observations only. No median or speedup follows from them.

The executable hash forms part of analysis identity, so the rebuilt executable cannot reuse the baseline's analysis/outcome keys. The bounded CAS also did not supply all required artifacts. These observations do not isolate why the final root action key changed or prove a cache-key regression in the candidate.

A subsequent unchanged-source candidate profile completed in 49.090628 s with a cached root. Its partial graph snapshot key differed from the resolution metadata seed key. Preparation preserved that snapshot and its position file, then removed those two disposable files. The next derivation took 52.806281 s; a subsequent warmed profile took 4.361234 s. The baseline profile took 4.151562 s. These are single, separately collected diagnostics with different preparation and root action keys, not a controlled before/after speed comparison.

The initial parameterized profile attempt failed because it passed a relative perf-output path while running in the Codex checkout. The corrected profiler resolves that path before invoking perf. The archive retains this failed attempt's metadata and error output.

## Provenance and evidence

The Codex revision, 16-CPU affinity, minimal environment and source revision match the preceding paired runs. [meta.json](meta.json) records the workspace, artifact/source hashes and both executable hashes. Baseline Struo SHA-256 is `fce6f4cd157261ea71162ac08e7bcb8e2bb7b732aad5a8dedc80012c3d6994ea`; candidate SHA-256 is `777970408a94379ef4686c3646be47c9478a9a7f0670c1a39b47aa3d7e981dc0`.

- [Attempted comparison driver](compare.py), [source patch](source.patch), [build log](build.log), and [targeted test log](input-layer-tests.log).
- [Baseline CPU report](baseline-perf.txt) and [warmed candidate CPU report](candidate-perf.txt).
- [Profile archive](profiles.tar.gz), containing profile metadata, stdout/stderr and receipt backups, plus raw perf captures for the baseline and warmed candidate. The larger preparation-only perf captures remain in local scratch; their metadata and logs are in the archive.
- [Parameterized profiler](profile.py). It takes an executable and a new absolute output directory, uses the prepared stateless workload from the preceding comparison, and removes its root receipt. Reproduce against matching prepared state, outside other measurements. The retained comparison driver deliberately fails its root-cache-hit control on a first candidate preparation rebuild.

Inherited-input traversal remains a measured optimization target. Neither this experiment nor the six-round comparisons show that Struo beats Cargo on local edits.
