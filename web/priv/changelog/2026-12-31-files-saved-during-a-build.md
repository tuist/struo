---
title: Keep files saved during a build out of the cache
date: 2026-12-31
---

Saving a file while a step was reading it could store the result under the file's
earlier contents. Going back to those contents, or building them on another computer
with the same cache, then returned the wrong result.

Struo now checks that the sources of a command or script stayed the same while it ran.
If one changed, the build finishes as before, but the result isn't cached and the next
build runs that step again.

Results cached by earlier versions may be affected, so this version doesn't use them.
Your first build after upgrading runs every command again. Older versions can keep using
the same cache, but they don't share command results with this one.

A run of a command that [writes to its own source inputs](/reference/modules/actions) is no
longer cached, unless its rule names those inputs in the new `rewritten_inputs` option.
Struo does this for you when a Turborepo or Nx task regenerates its package manifest or
the Prisma client, and when a Rebar config script generates sources.
