# Incremental Builds

You changed one library in an app that uses two. With an incremental build, you can rebuild the library and app while reusing the other library from the [cache](/guide/concepts#cache).

You can reuse results across copies of the project on your computer. To share them across machines, use a [remote cache](/guide/infrastructure/) and matching tools and settings.

::: cards
- checkup_list [Check what an edit rebuilds](/reference/cli/build): Change one file in a disposable copy and compare builds before and after the edit.

  Show which parts of a local build Struo reuses in this project. Read https://struo.run/docs-markdown/guide/local-execution/incremental-builds for exact steps and cache controls.

  Choose a safe build target with dependencies and inspect its actions before running. Run it twice unchanged and report built and cached targets. In a disposable copy, make one small source edit and build again; compare observed invalidation with the dependencies. Restore only that experiment's edit and check whether earlier results are reused. Show exact commands and summaries; explain any missing inputs or unavailable cache results.

  Keep the experiment local. Do not delete caches, change shared infrastructure, run deployment actions, overwrite my edits, or commit.
:::

<!-- reference -->

## What runs after an edit

Say `app` uses two libraries, `greeting` and `report`. You have built it once, and
now you change a line in `greeting`:

```sh
struo build app
```

```text
✓ report      cached
✓ greeting    built
✓ app         built

Done  2 built, 1 cached
```

Struo builds `greeting` again because its source changed, and `app` because it
uses `greeting`. Nothing that `report` reads has changed, so Struo reuses it.

Struo decides this for each [action](/guide/concepts#action), one command with the
files it reads. An action runs again when its command, its settings, or a file it
reads has changed. That includes files that other actions write, which is how an
edit reaches everything that depends on it.

| What you do | What Struo does |
| --- | --- |
| Edit a library | Builds it and what uses it. |
| Edit only `app` | Builds `app`, reuses both libraries. |
| Edit a README no action reads | Reuses everything. |
| Save a file unchanged | Reuses everything. |
| Undo an edit | Reuses the earlier results. |

An edit can also stop early. If an action runs again and writes exactly the same
files as before, Struo reuses everything that depends on it. For example, when you
reorder the input of a step that sorts it, only that step runs.

Undoing an edit is fast because the cache keeps earlier results and not only the
last one. The same goes for switching between branches.

## Across computers

The same rules apply when the results come from somewhere else. If CI has built
`main` and you pull it, your computer downloads those results and builds only what
your own edits affect. This needs a remote cache, and both computers need the same
tools and settings. [Use Struo in CI](/guide/ci) shows how to set it up.

## When nothing changed

Build again without an edit, and Struo sees that the whole target is up to date:

```text
✓ app         cached

Done  1 cached
```

It doesn't check the libraries one by one, so this is the fastest build you can
get.

On Linux, the first build starts a small background process that watches for
changes, so the next one doesn't have to look at every file. It stops when you
haven't built for a while. On macOS, Struo checks the files on each build, which
takes longer in a large repository.

In a container that runs one build and then goes away, the background process has
no time to pay off. Turn it off:

```sh
STRUO_CHANGE_TRACKER=0 struo build app
```

You get the same result.

## Make a single step faster

When a library changes, Struo compiles that library again, even for a one-line
edit. Some compilers can do less work by keeping their own files between edits. For
[Rust](/guide/graph/rust#local-incremental-compilation), Struo does this by itself.
If a large library in another language takes too long, you can turn it on for
[Kotlin](/guide/graph/kotlin#local-incremental-compilation),
[Swift on macOS](/guide/graph/apple/xcode#reuse-swift-objects-between-edits), and
[Swift on Linux](/guide/graph/apple/linux#local-incremental-swift-compilation).

Splitting a large library into smaller ones also helps, because each edit then
affects less code.

## Diagnose slow builds

Build the same target twice without editing anything. If the second build reuses
the results but still takes too long, check the time spent restoring them. A
small step can take longer to download than to run locally.

To see why Struo had to rebuild a target, [compare the two runs](/guide/memory/evidence). A change
to an input can make the old result unusable for this build. This is called
**cache invalidation**. The old result can still serve a build with the old inputs.

## If a build reuses too much or too little

If you suspect that a build uses something outdated, make Struo redo one kind of
work. Start with `STRUO_TARGET_OUTCOMES`:

```sh
STRUO_TARGET_OUTCOMES=0 struo build app
```

| Variable | What Struo does when you set it to `0` |
| --- | --- |
| `STRUO_TARGET_OUTCOMES` | Turns off reuse of saved target outcomes. Other caches still apply, so an unchanged build can still list only the requested target. |
| `STRUO_RESOLUTION_CACHE` | Reads your project files, such as package manifests, and works out the targets again. |
| `STRUO_ANALYSIS_MEMO` | Works out the commands for each target again. |
| `STRUO_TREE_DIGEST_CACHE` | Reads dependency directories in full instead of comparing file sizes and dates. |

These builds are slower, and they still use the cache for actions whose inputs
haven't changed. If one of them fixes the result, please
[report it](https://github.com/tuist/struo/issues), because the normal build should
give the same one. If a script or a target of your own is missing an input,
[check it](/reference/checks).

## Next steps

- [Local Cache](/guide/local-execution/local-cache): see and limit the space used by
  saved results.
- [Test Selection](/guide/graph/test-selection): run only the tests a change can
  affect.
- [Infrastructure](/guide/infrastructure/): choose where to keep a remote cache.
