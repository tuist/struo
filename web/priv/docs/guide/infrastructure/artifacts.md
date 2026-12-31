# Build Artifacts

Give teammates the files you tested without asking them to rebuild the project. An artifact is a package of those files. For a website, you can package `public/` and inspect the archive on your computer before you publish it.

::: cards
- file_text [Package a site locally](/reference/cli/artifact): Inspect the exported files before sharing a build.

  Read https://struo.run/docs-markdown/guide/infrastructure/artifacts for the exact steps. Help me package a local static site as an artifact and export it to a project-local directory. Ask which source directory to use, inspect the build steps for side effects, and keep changes local and reversible. Use no real secrets, remote writes, provisioning, or publication, including publish-on-build. Verify the exported archive contains the expected index file and that two exports of unchanged files have the same content identity. Report the commands, output paths, and any checks you could not run.
:::

<!-- reference -->

An artifact never changes after Struo creates it, so everyone who receives it gets the same files. Struo builds, packages, and uploads; the publication provider decides how people download, install, or open the result.

## Declare an artifact

The `artifact` [target kind](/reference/prelude/) packages files you select. Add this to `struo.star`,
next to a `public/` directory with your site:

```starlark
artifact(name = "site", srcs = ["public/**/*"])
```

Build it:

```sh
struo build site
```

```text
paths:
  .struo/out/site/artifact.zip
```

The ZIP keeps the paths from your package, such as `public/index.html`. Files are
packaged as readable but not executable. For a command-line tool, add
`file_mode = 0o755`.

App targets such as [`apple_application`](/reference/prelude/apple_application)
and [`android_binary`](/reference/prelude/android_binary) can be published
directly, without an `artifact` target. To check any target, run
`struo query artifacts <target>` and look at `supported`.

## Export and publish

Write the artifact to a directory, for example to upload it with your own tool:

```sh
struo artifact export site --output dist
```

```text
struo: artifact exported
/work/website/dist/bea6814e8fe7d7392d6cf9183877a8f9db47d08b54b65a59faf170bff8325ee0
```

The directory name identifies the content: the same files always produce the same
name. It holds the files plus a description of them.

To try publishing without a provider, publish to your own computer:

```sh
struo artifact publish site --provider local
```

This keeps the artifact under `.struo/artifacts` and prints its location. Deleting
`.struo` deletes it too, so export anything you want to keep.

## Choose publication infrastructure

To publish somewhere other people can reach, select an
[infrastructure provider](/guide/infrastructure/#available-providers) that
supports artifact publication in `struo.star`:

```starlark
use_infrastructure(artifacts = {"provider": "team"})
```

`team` is the name of an `infrastructure(...)` you declare. The provider's page
shows what goes in it, how to sign in, and how long it keeps artifacts. You choose
this provider separately from the ones for the cache and remote execution.

Then publish:

```sh
struo artifact publish site --track review
```

Struo builds the target, uploads it, and prints a link. `--track` is an optional
label, such as `review` or `beta`, that tells the provider what the publication is
for.

You can repeat the command safely. The same artifact, track, and Git commit give
you the existing publication. If Struo reports that it couldn't confirm the
upload, run the command again.

## Publish after successful builds

Applications can be published every time you build them. List the targets in
`struo.star`:

```starlark
use_infrastructure(publish_on_build = ["application"])
```

Then publish once with `--allow-on-build`, which lets later builds on this
computer publish to the same place:

```sh
struo artifact publish application --allow-on-build
struo build application
```

Struo publishes after every target you asked for has built successfully, even when
the result came from the cache.

Only some targets can publish this way: Apple applications for macOS and the
simulator, and Android APKs signed with the debug key. For other targets,
including the `artifact` kind, a build publishes nothing and prints no message.
Run `struo artifact publish` after the build instead. A target kind you write
yourself can [allow it](/reference/modules/#artifact-providers).

The permission belongs to this copy of the repository, this target, and this
destination. Give it again after you move the repository, switch computers, or
change the provider. Without it, builds never contact the provider to publish.

## Describe how content is consumed

By default an artifact is a download. To tell a provider how it can be used, add an
interface, a named description that the provider understands. This one says that
`site` is a static website:

```starlark
artifact(
    name = "site",
    srcs = ["public/**/*"],
    interfaces = {
        "dev.struo.static-http.v1": {
            "payload": "content",
            "spec": {"root": "public", "index": "index.html"},
        },
    },
)
```

`payload = "content"` refers to the packaged ZIP. `root` is the only directory that
may be served, and `index` is the page to open first.

An interface describes the artifact and never runs it. Struo doesn't host the site
or install the tool, and a provider that doesn't know an interface still offers the
download.

## Use artifacts from an agent

A coding agent can do the same through the
[MCP server](/reference/mcp/tools): `struo_query_artifacts` checks a target,
`struo_export_artifacts` exports it, and `struo_publish_artifacts` publishes it.
Exporting and publishing need `struo mcp --allow-run`. Sign in to the provider
yourself before you ask an agent to publish.

## Publication service contract

If you operate a service that should receive artifacts, see the
[Artifact Service Contract](/reference/infrastructure/artifacts) for the requests
it must answer and the format of an exported directory.

## Next steps

- [Available providers](/guide/infrastructure/#available-providers): find one that
  receives artifacts.
- [Use Struo in CI](/guide/ci): run the publish command in a workflow.
- [`artifact` reference](/reference/prelude/artifact): every setting of the target
  kind.
- [`struo artifact` reference](/reference/cli/artifact): every export and publish
  option.
