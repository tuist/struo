---
title: See when a missing tool comes from a cached step
date: 2027-01-01
---

When a target fails, Struo now names the `genrule` and script targets before it
that came from the shared cache instead of running on that computer. A tool such
a step installed outside its outputs is missing there, which used to look like an
unrelated error.

To avoid the problem, [make the tool an output](/reference/prelude/genrule#install-a-tool).
