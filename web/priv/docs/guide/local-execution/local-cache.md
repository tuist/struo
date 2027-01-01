# Local Cache

The local cache saves results on your computer so you can [skip work you've done before](/guide/local-execution/incremental-builds). If you're short on disk space, you can see how much the cache uses and preview how much space a smaller cache would free.

Your projects share one local cache. Lowering the limit for one project can remove results from others, so their next builds may take longer.

::: cards prompt
- checkup_list [Cache command reference](/reference/cli/cache): Check usage before changing the limit.

  How much disk space does Struo use on this computer? Run struo cache stats and explain where the current limit comes from. Check local_cache in struo.star and only the STRUO_CACHE_MAX_SIZE environment variable.

  Ask how much space I want to keep for cached results. Once I give you a budget, preview it with struo cache gc --max-size SIZE --dry-run. Report how much space I'd recover and which projects could be affected. Don't delete anything, run cleanup without --dry-run, or change settings.

  Read https://struo.run/docs-markdown/guide/local-execution/local-cache for the cleanup rules.
:::

<!-- reference -->

## See how much space it uses

Run this from your project directory. The `used` line shows the space your projects use together and the limit that applies here.

```sh
struo cache stats
```

## Keep the local cache bounded

By default, Struo aims to keep 20 GB of results. After a build or test, Struo checks the size in the background at most once an hour. It removes the least recently used results first and keeps anything used in the last hour. That means the cache can temporarily exceed the limit.

Change the size in your project's `struo.star`:

```starlark
local_cache(max_size = "50GB")
```

Use a size such as `"50GB"` or `"8GiB"`, or `0` to turn off automatic cleanup. The `STRUO_CACHE_MAX_SIZE` environment variable overrides the file for commands that inherit it.

## Free space now

Preview how much space you'd recover by keeping 5 GB. This leaves the cache untouched:

```sh
struo cache gc --max-size 5GB --dry-run
```

To free that space now, remove `--dry-run`. Manual cleanup can remove results you used in the last hour. It doesn't change the limit for future builds or delete anything from a remote cache.

```sh
struo cache gc --max-size 5GB
```

Without `--max-size`, manual cleanup uses the configured limit, or 20 GB if automatic cleanup is off. Passing `--max-size 0` explicitly asks Struo to empty the local cache.

## Work without the shared cache

If a [shared cache](/guide/infrastructure/) can't be reached, Struo does the work
itself, saves the result on your computer, and reports the problem in its log.
The same happens when you haven't signed in: Struo warns once and uses only the
local cache.

Rejected credentials are different: the command stops, so a wrong setup doesn't
go unnoticed. To work without the shared cache for one command, set
`STRUO_CACHE_PROVIDER=local`.

## Next steps

- [Restore a cached file](/examples/restore-a-file): check what happens when an output goes missing.
- [Memory Limits](/guide/local-execution/memory-limits): control how much work
  runs at once.
- [Infrastructure](/guide/infrastructure/): share results between computers.
