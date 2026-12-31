# Key Concepts

If you change how you package an app, why compile it again? Struo saves each step's result separately, so you can repeat just the packaging step.

Struo calls each step an [action](#action). The files and settings it reads are
its inputs. Struo compares those inputs to decide whether it can reuse the
result, so a missing input can lead to an outdated result.

::: cards
- checkup_list [Map one target to its actions](/reference/mcp/tools): Connect the vocabulary to a build in your own project.

  Run `struo query targets` as described at https://struo.run/docs-markdown/reference/cli/query/targets and pick one target from the output. Show me its dependencies and the steps that produce its outputs. If it's safe to build locally without external writes, build it twice without editing any files. Use the terms in https://struo.run/docs-markdown/guide/concepts to explain which steps ran again, which reused results and what evidence you found. Flag anything you couldn't verify.
:::

<!-- reference -->

## Action

Every project starts small. Yours has a few source files, and you want an app out of
them. To get it, you generate some code, compile everything, and package the result.

Each of those steps is an action: one command that reads some files and usually writes
new ones. Compiling reads your source files and writes compiled code. Packaging reads
the compiled code and writes the app.

Actions do all the work in Struo. But you don't want to list them, in the right order,
every time you need the app.

## Target

A target is a part of your project with a name, such as an app, a library, or a set of
tests. Instead of listing actions, you give Struo a target and a verb that says what to do
with it. Struo works out the actions:

::: actions
- `struo build app`: generate code → compile → package
- `struo run app`: generate code → compile → package → start
- `struo test app_tests`: generate code → compile → package → test
:::

Building and running the app start with the same actions, but running it adds one more. The
target is the same in both, and the verb makes the difference.

Struo can work this out because a target holds what it needs to know about that part of
your project: which files it's made of, what else it needs, and what can be done with it.
An app can be built and run, while a library can only be built.

## Cache

You ask for the app again, but you haven't changed anything since the last time. The
result will be the same, so waiting for it is wasted time.

Struo avoids that wait by keeping the result of each action in a cache. To find a result
again, it gives every action a **fingerprint**: a code worked out from everything that can
affect the result, such as the command and the contents of the files it reads. If nothing
changes, the fingerprint stays the same. If anything does, you get a different one.

::: illustration cache
- Compile the same files: the fingerprint is still `9f2c41`, and the cache has compiled
  code under it. That is a cache hit, so Struo reuses the result.
- Compile edited files: the fingerprint is now `d07b8e`, and the cache has nothing under
  it yet. That is a cache miss, so Struo runs the action and saves the result.
:::

Before it runs an action, Struo looks up its fingerprint. If the cache has a result for
it, you get that result right away, which is called a **cache hit**. If you have edited a
file, the fingerprint is new and there is nothing to find. That is a **cache miss**, so
Struo runs the action and saves the result for next time. You don't have to remember what
changed or clean anything up.

Because each action is saved separately, often only some of them run again. If you change
only how the app is packaged, Struo reuses the compiled code and packages it once more.

## Graph

An app rarely stays alone. You move some of its code into a library, and the library gets
tests of its own. Each of these is a target, and some of them need others. The graph is
all of your targets, together with what each one needs:

::: illustration graph
- `app_tests` needs `app`.
- `app` needs `library`.
- `library_tests` needs `library`.

When you edit `app`, `app_tests` runs again. `library` and `library_tests` are reused.
:::

The graph lets Struo answer a question that gets harder as a project grows: what does this
change affect? If you edit the app, its tests have to run again, but the library and its
tests don't. If you edit the library, everything that needs it has to follow.

This kind of graph is called a
[directed acyclic graph](https://en.wikipedia.org/wiki/Directed_acyclic_graph), or DAG.
Every arrow points from a target to something it needs, and following the arrows never
brings you back to where you started. That way, Struo always knows what to do first.

You may already have a graph without calling it that, because many build tools describe
one in their own files. Struo can read those and make them part of its graph. You declare
whatever they leave out, and everything ends up in one place.

## Infrastructure provider

So far, everything has happened on your computer. Then a teammate joins, and you set up CI
to run the tests. Three computers now build the same app from the same files, and each of
them does all the work, because none can see what the others have finished.

An infrastructure provider is a service that connects them. It can help in three ways:

- A **shared cache** lets one computer reuse what another has finished. When a
  teammate has built the app on the same kind of computer as yours, you download the
  result instead of building it again.
- **Remote execution** runs actions on other computers, which helps when they are too
  heavy for yours or need a different operating system.
- **Observability** lets you follow what runs, wherever it runs.

Providers differ in what they offer, and you choose the ones that suit you. Your targets
don't change when you switch, and you don't need a provider to start.

## Loop

Building and testing is only part of your work. Before you share a change, you probably
follow a routine: run the tests, look at the result, fix what's wrong, and start again
until you're happy with it.

A loop is that routine written down, so that Struo can follow it. It can run your tests,
ask a coding agent to fix what failed, and wait for a person to approve the result. If
something isn't right, it goes back and tries again:

::: illustration loop
1. Run the tests. If they fail, an agent fixes the code and the tests run again.
2. When they pass, a person reviews the result. If it's not right yet, it goes back to the
   agent.
3. When the person approves, the loop is done.
:::

The graph can't express this, because its arrows never lead back. It knows what your
project is made of, and a loop adds what to do with it, in what order, and when to stop.

## `struo.star`

You have now met targets, providers, and loops, and some of them need to be written down
somewhere. That place is `struo.star`, a file at the root of your repository.

You only write what Struo can't find out on its own. If it can read your project, you can
build and test without this file, and add it the day you want to share a cache, declare
another target, or write your first loop. Everyone who works on the project then uses the
same definitions, and so do CI and coding agents.

## Next steps

You don't need a big project to try these ideas. A script you already have is enough: add
a few lines to cache it, then connect an infrastructure provider to share its result or
run it on another computer.

- [Scripts](/guide/scripted/): try caching and remote execution on a script of your own.
- [Getting Started](/guide/getting-started): choose another way to start.
- [Language](/guide/language): learn more about the graph, loops, and `struo.star`.
