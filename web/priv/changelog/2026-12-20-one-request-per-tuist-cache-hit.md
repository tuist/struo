---
title: One request per Tuist cache hit
date: 2026-12-20
---

A graph build that reused a result from a Tuist or other REAPI cache used to
ask for the result and then ask whether every file it names was still stored,
two round trips one after the other at every level of the graph. The cache
already confirms that before it answers, so Struo now trusts the answer and
asks the cache to send small files, such as captured output, inside it. A
file that later turns out to be gone is rebuilt as before. Restoring a
15-action graph from a fresh checkout at 150 ms latency now takes 4.7 s
instead of 5.9 s.
