# Open cache bugs: how to reproduce them

Not for main. These scripts were written while fixing warm caches on 1 January 2027.
`poison.py` loads `rules.py` from `~/.cache/undecl/`, so copy the files there first.
Run each with `python3 -I`.

- Output description race (`record_outputs`), also in 4.12.0: `record_hole.py BIN LABEL`.
  Struo can pair an output's current description with an older digest when the file
  is replaced during a build. Planned fix: record the description taken before
  hashing, and nothing if the file changed. Not started.
  `hole.py SHAPE REPS LABEL=BIN ...` overwrites an output at set times and counts wrong
  saved results. Shapes are `one` (one 600 MB output) and `two` (70 MB, then 600 MB).
  It was recovered from the thread's history and only checked for syntax since. It
  needs Linux, CPUs 0 to 3 and a file of about 600 MB at `/workspace/hole/body`.
  On 1 January, 5 repeats at 18 delays gave, for `one` and `two`, 27 and 33 wrong
  results of 90 on main (`ec937becc`) and 0 of 90 for both with the three speed
  commits (`c4f1dfa4a`). The race is narrower with them, not closed: an earlier
  branch run of `record_hole.py` hit it once in three tries.
- Turborepo reads an older `dist`, also in 4.12.0: `poison.py OLDBIN NEWBIN`.
  Draft fix on `draft/turbo-stale-dist`. Still open: two independent tasks that
  write one `dist` can leave the older file. The last symlink changes are not reviewed.
- Container image planners (`oci_image`, `oci_index`) fail in a fresh checkout:
  `ONLY=oci rules.py LABEL=BIN`. They do not declare the layers and manifests they
  read. Fix in `oci.star`: declare them. Not started.
- Undeclared dependency outputs: `probe2.py`, `probe3.py BIN` and
  `probe4.py LABEL=BIN`. Paths written only inside another step's file still fail.
- `track_reads` on Linux loses relative reads and folder listings, also in 4.10.0.
  The tracer is `crates/struo-foundation/src/access_trace/linux.rs`. Suspected
  cause: it resolves the working directory of the wrong process inside the sandbox
  and drops the read silently. No script or fix exists.
