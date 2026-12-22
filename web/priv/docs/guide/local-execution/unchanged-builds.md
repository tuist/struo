# Unchanged Builds

When nothing changed since your last build, Struo returns almost at once. This works
without any setup. Read on if you build in short-lived containers, or if you want to rule
out reuse while debugging.

## See it work

Build a [target](/guide/concepts#target) twice:

```sh
struo build app
struo build app
```

The second build reports `cached` and finishes much faster, because Struo knows that no
file it used has changed. Struo notices edits, new and deleted files, and files restored
with an old date.

On Linux, Struo starts a small background process on the first build in a repository. It
watches for changes, so the next build doesn't have to look at every file. It stops when
you haven't built for a while, and the build after that is a little slower.

On macOS there is no background process. Struo checks the files on each build, which takes
longer in a large repository.

## Skip the change tracker

In a container that runs one build and then goes away, the background process has no time
to pay off. Turn it off:

```sh
STRUO_CHANGE_TRACKER=0 struo build app
```

Struo then checks the files itself and gives the same result. `false` works like `0`.
Setting it to `1` on macOS does nothing.

## Turn off reuse while debugging

If you suspect that a build uses something outdated, make Struo redo one kind of work.
Start with `STRUO_TARGET_OUTCOMES`:

```sh
STRUO_TARGET_OUTCOMES=0 struo build app
```

| Variable | What Struo does when you set it to `0` or `false` |
| --- | --- |
| `STRUO_TARGET_OUTCOMES` | Checks every target again instead of trusting the last build. |
| `STRUO_RESOLUTION_CACHE` | Reads your project files, such as package manifests, and works out the targets again. |
| `STRUO_ANALYSIS_MEMO` | Works out the commands for each target again. |
| `STRUO_TREE_DIGEST_CACHE` | Reads dependency directories in full instead of comparing file sizes and dates. |

These builds are slower. If one of them fixes the result, please
[report it](https://github.com/tuist/struo/issues), because the normal build should give
the same one.

They don't turn off the cache: an action whose inputs haven't changed is still restored.
To check whether an action itself gives the same result twice, see
[Check a Script or Build](/guide/scripted/checks).

## Next steps

- [Local Cache](/guide/local-execution/local-cache): see and limit the space used by saved
  results.
- [Query Action Evidence](/guide/memory/evidence): find out why something ran again.
- [Use Struo in CI](/guide/ci): reuse results in containers through a shared cache.
