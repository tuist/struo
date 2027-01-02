# Incremental Builds

After an edit, Struo builds only what the edit can affect and takes the rest from the [cache](/guide/concepts#cache). That is an incremental build. This page shows what runs again and why, and what to do when a build repeats more than you expect.

::: illustration incremental-builds
With an empty cache, Struo builds both libraries and the app. Edit only the app and Struo rebuilds it, reusing both libraries.
:::

## What runs after an edit

The app in the picture, `app`, uses two libraries, `greeting` and `report`. Editing
the app leaves both libraries alone. Now change `greeting` instead:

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

Struo checks the command, settings and input files for each [action](/guide/concepts#action).
If any of those change, Struo looks for a result that matches the new inputs.
If it can't find one, it runs the action. Some steps always run, such as Xcode
script phases that declare a dependency file.

| What you do | What Struo does |
| --- | --- |
| Edit a library | Builds it and what uses it. |
| Edit only `app` | Builds `app`, reuses both libraries. |
| Edit a README no action reads | Reuses everything. |
| Save a file unchanged | Reuses everything. |
| Undo an edit, or switch back to a branch | Reuses the earlier results, as long as they are still in the cache. |

An edit can also stop early. If an action runs again and writes exactly the same
files as before, Struo reuses everything that depends on it. For example, when you
reorder the input of a step that sorts it, only that step runs.

To see this in your own project, run `struo build`, change one source file and build
again. Your list will be longer than the one above, because it also shows tests and
the packages you depend on. Then undo the edit and build once more. The `built` and `cached` lines show
what Struo reused each time.

## Across computers

The same rules apply when the results come from somewhere else. If CI has built
`main` and you pull it, your computer downloads those results and builds only what
your own edits affect. This needs a [shared cache](/guide/infrastructure/), and both
computers need the same operating system, architecture, tools and settings.

## When nothing changed

Build the app again without an edit and Struo can reuse the whole target:

```text
✓ app         cached

Done  1 cached
```

It doesn't check the libraries one by one, so this is the fastest build you can
get. When Struo does have to check each target, you see all of them, each marked
`cached`.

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

If the second build runs something again, [compare the two runs](/guide/memory/evidence#find-what-changed)
to find the input that changed.

## If a build reuses too much or too little

If you suspect that a build uses something outdated, make Struo redo one kind of
work. Start with `STRUO_TARGET_OUTCOMES`:

```sh
STRUO_TARGET_OUTCOMES=0 struo build app
```

| Variable | What Struo does when you set it to `0` |
| --- | --- |
| `STRUO_TARGET_OUTCOMES` | Checks a target's own steps again instead of accepting its last result as a whole. Steps whose inputs haven't changed still come from the cache, so the lines you see can stay the same. |
| `STRUO_RESOLUTION_CACHE` | Reads your project files, such as package manifests, and works out the targets again. |
| `STRUO_ANALYSIS_MEMO` | Works out the commands for each target again. |
| `STRUO_TREE_DIGEST_CACHE` | Reads dependency directories in full instead of comparing file sizes and dates. |

These builds are slower, and they still use the cache for actions whose inputs
haven't changed. If one of them fixes the result, please
[report it](https://github.com/tuist/struo/issues), because the normal build should
give the same one. If a script or a target of your own is missing an input,
[check it](/guide/scripted#find-an-input-you-forgot).

## Read next

- [Run Affected Tests](/guide/graph/test-selection): run only the tests a change can
  affect.
- [Local Cache](/guide/local-execution/local-cache): see and limit the space that
  saved results take.
