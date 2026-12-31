# Local Cache

If you're low on disk space, run `struo cache stats` to see how much room saved results take up. Your projects share one local cache, so lowering the default 20 GB limit in one project can remove results from others.

::: cards
- checkup_list [Check local cache usage](/reference/cli/cache): Check your current limit and choose a new one without deleting files.

  Help me choose a local Struo cache limit. Read https://struo.run/docs-markdown/guide/local-execution/local-cache for exact steps, defaults, and shared-cache behavior.

  Run struo cache stats and inspect local_cache in struo.star and whether STRUO_CACHE_MAX_SIZE overrides it. Report the measured usage and effective setting without exposing unrelated environment variables. Ask what disk budget I want, then propose a minimal local change and show how to verify the parsed setting and cache statistics. Explain that eviction affects all local projects and later work may need to run again.

  Keep changes local. Do not run garbage collection, delete cache files, change shared cache configuration, or commit.
:::

<!-- reference -->

## See how much space it uses

```sh
struo cache stats
```

## Keep the local cache bounded

Struo keeps the cache under 20 GB. When it grows past that, Struo removes the
results you haven't used for the longest time. Cleanup runs in the background
after a command finishes. A removed result is not lost work: Struo runs the
action again the next time you need it.

Change the size in your project's `struo.star`:

```starlark
local_cache(max_size = "50GB")
```

Use a size such as `"50GB"` or `"8GiB"`, or `0` to turn off automatic cleanup. To
set one size for the whole computer, set the `STRUO_CACHE_MAX_SIZE` environment
variable, which overrides the file.

Because all projects share the cache, a small limit in one project also removes
results of the others.

## Free space now

```sh
struo cache gc --max-size 5GB
```

This removes results until the cache fits, including ones you used today.
Without `--max-size`, it uses the configured limit. It never deletes anything
from a shared cache.

## Work without the shared cache

If a [shared cache](/guide/infrastructure/) can't be reached, Struo does the work
itself, saves the result on your computer, and reports the problem in its log.
The same happens when you haven't signed in: Struo warns once and uses only the
local cache.

Rejected credentials are different: the command stops, so a wrong setup doesn't
go unnoticed. To work without the shared cache for one command, set
`STRUO_CACHE_PROVIDER=local`.

## Next steps

- [Memory Limits](/guide/local-execution/memory-limits): control how much work
  runs at once.
- [Infrastructure](/guide/infrastructure/): share results between computers.
