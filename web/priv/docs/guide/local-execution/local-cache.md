# Local Cache

Struo keeps finished work in one cache on your computer, shared by every project
and every copy of a repository. It cleans up after itself, so most people never
need this page.

## See how much space it uses

```sh
struo cache stats
```

## Keep the local cache bounded

Struo keeps the cache under 20 GB. When it grows past that, Struo removes the
results you haven't used for the longest time. Cleanup runs in the background
after a command finishes. A removed result is not lost work: Struo runs the
action again the next time you need it.

Change the size in your project's root `struo.toml`:

```toml
[local_cache]
max_size = "50GB"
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
