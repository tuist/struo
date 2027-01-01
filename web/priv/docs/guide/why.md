# Why Struo

Struo is a language and an automation engine. You use the language to describe the work that tells you, or your agent, whether a change is good: building the project, running its tests, checking the code. The engine carries it out, skips what it can, and keeps a record of what ran. Where the work runs is a separate decision.

Most automation doesn't separate the two.

## Your automation belongs to your provider

Automation usually lives in a CI workflow, written in the format of the service that runs it. Move to another service and you rewrite it.

It's also hard to use from anywhere else. Developers want to know whether a change works before they push it, and so do coding agents, which may check their work many times before they finish. Neither should have to push a commit and wait for CI to find out, or keep a second copy of the same steps to run locally.

With Struo, the description lives in your repository and belongs to your project. This one describes the tests for a shopping cart, written with Vitest:

```starlark
vitest_test(
    name = "cart_tests",
    srcs = ["cart/**/*.js"],
)
```

You, your agent and CI all run it the same way:

```sh
struo test cart_tests
```

## A description can be optimized

A shell script tells the computer what to do, one line after another. Nothing in it says which lines depend on each other, or what each one reads. All a CI service can do is run it from top to bottom.

The description above says more. It names the files the tests read, so Struo knows when their result can change. That opens up choices a list of commands doesn't:

- If those files haven't changed, Struo can reuse the last result.
- If a change only touches files that belong to other tests, it can leave these out.
- If two pieces of work don't need each other, it can run them at the same time.
- If the work should run on another computer, it knows which files to send.

You don't write any of that into your automation. As Struo gets better at it, work you've already described gets faster too.

## You can see what ran

When a CI job fails, all you usually have is a log. Struo knows the work as separate pieces, so it can tell you which ones ran, which were reused, which failed and how long each took. You can ask after the terminal is closed, and an agent can ask the same question:

```sh
struo query evidence
```

[What ran](/guide/memory/evidence) shows how to read the answer, and how to find out why something ran again.

## Choose the infrastructure separately

Nothing in `cart_tests` mentions a service, because the tests don't need one. They run on your computer. When you want to share results with your team, name an [infrastructure provider](/guide/infrastructure) next to it:

```starlark
infrastructure(
    name = "team_cache",
    kind = "http_cache",
    url = "https://cache.example.com",
    auth = {"kind": "bearer", "token_env": "BUILD_CACHE_TOKEN"},
)

use_infrastructure(cache = {"provider": "team_cache"})
```

Change providers and you change this part. The tests stay as they are, and so does the command that runs them. Running work on a provider's computers works the same way, with [`--remote`](/guide/infrastructure/remote-execution) added to the command.

That also leaves providers free to compete on being fast, cheap or reliable, instead of on how hard they are to leave.

## Keep the projects you have

Much of your project is already described, in a `Cargo.toml`, a `Package.swift` or an Xcode project. Struo [reads those files](/guide/graph/ecosystems), so you don't have to describe the same thing twice. You use [the language](/guide/language) for what they leave out.

You can also start smaller than that, with [one script](/guide/scripted).

## When you don't need Struo

If one tool covers your whole project and everything runs in seconds, keep it. The same goes for a Bazel setup your team already trusts.

## Read next

[Getting started](/guide/getting-started) shows Struo skip work it has already done. [Key concepts](/guide/concepts) explains the words the rest of the documentation uses. If you're comparing Struo with a build system, see [Bazel alternatives](https://struo.run/compare/bazel-alternatives).
