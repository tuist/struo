# Codex incremental-cli: Struo 3.5.1 and Cargo

This population builds the root Codex CLI, with cli source edits and 20 alternating pairs. It uses the published Linux Struo 3.5.1 executable. See the [comparison method and release provenance](../README.md).

## Results

| Route | Scenario | n | Median (s) | Minimum (s) | Maximum (s) |
| --- | --- | ---: | ---: | ---: | ---: |
| cargo | noop | 20 | 1.039073 | 0.955589 | 1.122777 |
| cargo | edit | 20 | 12.636456 | 11.690738 | 14.117471 |
| incremental | noop | 20 | 0.099676 | 0.091370 | 0.119458 |
| incremental | edit | 20 | 13.812698 | 13.088597 | 18.197153 |
| incremental | edit + following collection | 20 | 13.891490 | 13.186488 | 18.606713 |

The edit-plus-collection row adds each edit's following explicit Struo cache collection before taking the median. Cargo retains its native cache policy. The [compiler audit](compiler-audit.json) retains paired edit ratios, sampled compiler/linker commands and maintenance costs. A ratio below one favors Struo; overlapping samples do not establish equivalence.

## Correctness and evidence

The driver checked changed binary hashes, embedded edit markers and successful `--version` output for both routes. After the sequence, it reverted the source, removed the final CLI artifact and rebuilt each route, then checked that no edit marker remained. These checks do not run the Codex test suite or establish full behavioral equivalence.

The [metadata](meta.json), [samples](samples.jsonl), [validations](validations.jsonl), [maintenance](maintenance.jsonl) and [executed driver](run.py) describe this population. `raw.tar.gz` also contains every stdout/stderr log, edit patch, sampled process command and Struo session log, including preparation and restore controls. All observations remain in the population.

Regenerate the summary with `python3 summarize.py .`; compare it with `summary.json`. To regenerate the compiler audit, extract `raw.tar.gz` and run `python3 audit.py codex-final-incremental-cli-rerun`. For collection-inclusive medians, add each `maintenance.jsonl` duration to the matching variant's `edit-ROUND` sample before taking the median. Check retained files with `sha256sum --check checksums.sha256`.
