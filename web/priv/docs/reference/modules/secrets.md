# Secrets in modules

`secret(name, ...)` declares a credential by what it is for and where its value can
come from. The value is never part of the declaration. Printing a secret shows
`secret("name")`, and Struo reads the value on the computer that uses it, when
something needs it. For a walkthrough, see [Secrets](/guide/security/secrets).

```starlark
forge_write = secret("forge-write", sources = [
    secret_from_user_config(),
    secret_from_env("STRUO_FORGE_WRITE"),
    secret_from_command(["secret-tool", "lookup", "service", "struo-bot"]),
])
model_key = secret("model", source = secret_from_env("MODEL_API_KEY"))
```

`secret` takes exactly one of `source` and `sources`. Names use lowercase letters,
digits, `-` and `_`. Pass the secret itself to whatever uses it, never its name.

| Source | Reads | Available when |
| --- | --- | --- |
| `secret_from_env(name)` | A variable from the environment Struo started with | The variable is set, even to an empty value |
| `secret_from_command(argv, *, timeout_seconds = 30, json_path = None, version_json_path = None)` | A command's standard output, up to 64 KiB, without the last line ending | The program is found |
| `secret_from_file(path, *, json_path = None, version_json_path = None)` | A file at an absolute path outside the workspace | The file exists |
| `secret_from_user_config()` | The source that this computer's user configuration names | The configuration has an entry for the secret |
| `secret_from_provider(provider, reference)` | A secrets manager that `struo.star` declares with `secret_provider(name = ...)`; see [Secret providers](/reference/manifest/#secret-providers) | The source that the provider returns is available |

Struo uses the first available source. If that source fails, or returns fewer than 8
bytes, the secret fails. Struo never tries the next one, so a broken session is not
replaced by another credential.

| Option | Meaning |
| --- | --- |
| `json_path` | Dot-separated path of a string field, when the content is JSON |
| `version_json_path` | Path of a string or number field with the value's version, for access records. Needs `json_path` and a different field. A version has at most 128 letters, digits, `.`, `_`, `:` or `-`, and cannot contain the value |
| `timeout_seconds` | At most 300 |

A command's program is an absolute path or a plain name. Struo looks a plain name up
on `PATH` without the workspace's directories, so a program in the repository never
runs. The command starts in the root directory, with that same `PATH` and without
variables that name a workspace directory. It must exit with status 0.

The user configuration, `~/.config/struo/config.toml`, sets a computer's own source:

```toml
[secrets.forge-write]
source = { command = ["/usr/bin/security", "find-generic-password", "-s", "struo-bot", "-w"] }
```

`source` sets one of `env`, `command` (with an optional `timeout_seconds`) or `file`
(with an optional `json_path`). An entry works only for a secret that lists
`secret_from_user_config()`. Otherwise the consumer refuses it.

## Secrets in actions

`run_action(secrets = {"VAR": secret_value})` hands a secret to a command as an
environment variable:

```starlark
registry = secret("registry", sources = [
    secret_from_provider("team", "ci/registry-token"),
    secret_from_env("CI_REGISTRY_TOKEN"),
])

run_action(
    argv = ["publish", "--registry", "https://registry.example.com"],
    secrets = {"REGISTRY_TOKEN": registry},
    outputs = [receipt],
    cacheable = False,
)
```

Analysis records the secret's name and sources, never its value. Struo reads the
value when the command starts, at most once per run.

`secret_caching` decides whether the result can be reused:

| Value | Meaning |
| --- | --- |
| `"never"` | The default. Requires `cacheable = False`. The action always runs, and its outputs stay in this computer's cache |
| `"local"` | The secret is not in the cache key, and results stay in this computer's cache |
| `"identity"` | Struo reads the secret before the cache lookup and adds a fingerprint of it to the cache key. Results are shared only when the root manifest calls [`secret_fingerprints`](/reference/manifest#secret-fingerprints) and its variable is set. A later build always checks the secret again |

`"local"` and `"identity"` reject `cacheable = False`, and `secret_caching` without
`secrets` is an error.

- The action runs on this computer. It cannot use an infrastructure provider's
  workers, `private_artifact_outputs`, `inherit_parent_env`, `stdout` or `stderr`.
- A secret is a whole variable. `argv`, `env` and argument files cannot contain one,
  and a variable cannot be in both `env` and `secrets`. Names that change how
  programs load, such as those starting with `LD_` or `DYLD_`, are refused.
- Every action that uses a secret must declare it with the same sources.
- Struo replaces the value with `***`, raw or encoded, in the command's output and
  in failure messages. It does not change files that the command writes, so do not
  write the value into an output.
- Each use is recorded with the secret's name, the action, and the kind of source and
  provider. See [Access Records](/guide/security/secrets#see-which-steps-used-a-secret).
