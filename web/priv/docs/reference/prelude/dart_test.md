# `dart_test`

Runs `dart test` in the package directory `dir` with one locked dependency
set in `deps`. The `test` verb reports the package as one suite and exposes
`default`, `test_results` and `logs`. The log contains the individual tests.
Struo doesn't filter or shard cases inside the suite.

`cache` defaults to `False`. Set it to `True` only when every input is
declared. `env_inherit` lists non-secret host variables to pass to the
suite and include in its cache key. Struo doesn't track external reads.
For discovered suites, use `cache_tests`, `test_env_inherit` and `test_data`
on [pub_workspace](/reference/prelude/pub_workspace).
