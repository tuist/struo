---
title: Faster scheduling for builds with shared inputs
date: 2026-12-02
---

Action batches with many shared inputs now spend less time checking whether
another target produces an input. Warm builds can start cache lookups sooner
without changing when producer outputs are ready to use.
