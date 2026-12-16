# Watcher-fixed preparation stopped by disk capacity

This unpublished attempt used the watcher-fixed executable identified in [build-provenance.json](build-provenance.json). Cargo's seed succeeded. The stateless Struo seed failed while restoring its cached root Codex executable with `No space left on device`. The driver never reached warm measurements, so this attempt establishes no build-speed comparison.

All workload state was on the same physical ext4 filesystem. Restoring the approximately 1.5 GB executable needed staging space in addition to the previous output. The follow-up removed the previous CLI output before preparation restores and retained the managed compiler-state budget of 2 GiB. Both Struo caches had a 4 GiB cap; Cargo retained its defaults.

The preparation restore logs include a subsequent incremental restore failure and successful retry after removing that route's previous CLI output. Preparation overlapped a source build and is not cold-build or warm-build evidence. The later comparison uses a separate results directory and new seeds.

Evidence: [driver output](driver.log), [samples](samples.jsonl), [metadata](meta.json), [source patch](source.patch), [executed harness](run.py), [preparation failure](preparation-restore-failure.log), [preparation retry](preparation-restore-retry.log), and [archived raw logs](raw.tar.gz). The directory also retains the release-build log, socket regression before/after logs and semantic smoke-test log. Those checks are separate from performance measurements.
