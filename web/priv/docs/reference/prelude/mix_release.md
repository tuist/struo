# `mix_release`

A `mix_release` assembles a Mix release from a compiled
[`mix_project`](/reference/prelude/mix_project). Declare one for each release you ship.
`mix_workspace` creates one for a plain Mix project.

## Example

```starlark
mix_project(
    name = "application_prod",
    srcs = ["lib/**/*"],
    deps = ["./dependencies_prod"],
    app_name = "greeting",
    mix_env = "prod",
)

mix_release(
    name = "release",
    srcs = ["mix.exs"],
    deps = ["./application_prod"],
    manifest = "mix.exs",
    config = ["config/**/*.exs"],
    pre_tasks = [["assets.deploy"]],
)
```

Print the complete starter, with its source files:

```sh
struo query example mix_release mix-project-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `mix.exs` | Package-relative Mix project manifest |
| `lockfile` | string | no | `mix.lock` | Package-relative lockfile staged when present |
| `release_name` | string | no | empty | Configured release name; the project default is used when omitted |
| `pre_tasks` | list&lt;list&lt;string&gt;&gt; | no | `[]` | Ordered Mix tasks and their exact arguments run before assembly |
| `release_args` | list&lt;string&gt; | no | `[]` | Additional arguments passed to `mix release` |
| `config` | list&lt;string&gt; | no | `["config/**/*.exs"]` | Configuration files staged into the isolated project |
| `config_files` | list&lt;string&gt; | no | `[]` | Additional configuration files |
| `data` | list&lt;string&gt; | no | `[]` | Project files available to pre-release tasks and assembly |
| `tools` | list&lt;string&gt; | no | `[]` | Executable or support files available to pre-release tasks |
| `os_env` | map&lt;string, string&gt; | no | `{}` | Environment values exported during assembly |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment names inherited by the action |
| `env` | map&lt;string, string&gt; | no | `{}` | Explicit environment values exported during assembly |
| `cacheable` | bool | no | `true` | Whether a successful release can be restored from the action cache |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `mix_project` | Exactly one compiled first-party Mix project |

## Providers and verbs

The target emits `mix_release`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `release` |

The provider contains the assembled `release_dir`, the release log, the warning log, the
application name, and the inputs that affect it.

## How a release is assembled

Struo copies the manifest, lockfile, configuration, data, tools, the compiled project, and its
dependencies into a private project. It runs `pre_tasks` there in order, such as
`assets.deploy`, and then `mix release` with compilation and dependency checks turned off. Files
that compilers generated outside the application directory are there too, so asset tasks can use
them even when the project came from the cache.

The release uses the `mix_env` of its `mix_project`, so point it at a `prod` project for
deployment. It runs only on the operating system and processor architecture it was assembled on.

## Sources

- [Mix releases](https://hexdocs.pm/mix/Mix.Tasks.Release.html) documents release naming,
  configuration, assembly, and runtime behavior.
