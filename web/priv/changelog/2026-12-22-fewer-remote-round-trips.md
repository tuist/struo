---
title: Remote builds wait less on the network
date: 2026-12-22
---

Builds that run on Tuist Linux workers or a Remote Execution API service now
make far fewer round trips per action. In a chain of actions that each read the
previous one's output, a small action used to wait for 11 round trips and now
waits for 3. With 100 ms between Struo and the service, that takes a chain of
ten from about 12 seconds to about 4.

Builds with many independent actions gain too. Small reads and cache writes
used to queue for memory they did not need, and now travel together. With the
same 100 ms, 200 small actions finish in about 2.5 seconds instead of 8.5.

Struo now publishes results to the cache while later actions run, remembers
which inputs the service already holds, and looks up a cached result while it
uploads the inputs. A build still finishes publishing before it exits, also
when an action fails.

Read [Latency](/guide/infrastructure/remote-execution#latency) for what still
depends on the distance to the service.
