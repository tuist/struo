---
title: Remote chains no longer wait for downloads
date: 2026-12-22
---

When a target runs a chain of actions on Tuist Linux workers or a Remote
Execution API service, Struo now starts the next action while the previous
one's outputs are still downloading. With 100 ms to the service and a 100 Mbps
link, a chain of ten actions that each write 4 MB takes about 5.4 seconds
instead of 7.9.

Results and cache keys do not change. The build uses an early run only when the
downloaded files lead to exactly the same action.

Read [Latency](/guide/infrastructure/remote-execution#latency) for which
actions can start early.
