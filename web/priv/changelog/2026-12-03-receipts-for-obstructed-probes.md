---
title: "Unchanged builds reuse their receipt in two more cases"
date: 2026-12-03
---

After a successful build, Struo stores a receipt of what the build observed on
the host, and an unchanged build that still matches its receipt returns without
analysing the graph again. A build that probed a path below a regular file,
such as `benches/README.md/main.rs` during Cargo target discovery, never got a
receipt, because that probe fails with "not a directory" and Struo could not
record the answer. Every later build of that target then repeated the full
analysis.

Struo now records such a path as obstructed, a state distinct from absent. The
receipt is reused while the obstruction remains, and it is discarded when the
obstructing file is removed or becomes a directory. On a Cargo workspace with
65 resolution rounds, an unchanged single-target build dropped from about 0.7
seconds to about 10 milliseconds.

A build that observed the workspace root itself, as Go builds do, also never
reused its receipt: the root was described together with Struo's own `.struo`
directory, which every build writes to. That directory is now left out of the
description. Its build outputs are still checked through the change tracker,
and every other entry under the root still discards the receipt when it
changes. An unchanged Go build of a 72-action project dropped from about 0.34
seconds to about 0.06 seconds.
