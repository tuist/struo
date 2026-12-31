# Secret Sources

You keep a token in your laptop's keychain, but CI reads it from a password manager. Give the token one name in the build and list the places to look for it in order.

Struo skips unavailable sources. If it finds the password manager but the vault is locked, it stops with an error instead of trying another credential.

::: cards
- checkup_list [Check secret source ordering](/reference/manifest#secret-providers): Make fallback rules explicit before using real credentials.

  Read https://struo.run/docs-markdown/guide/security/secret-sources for the exact steps. Review the sources of an already declared secret without reading real values or invoking password managers. Draft local, reversible changes using placeholder references. Use no real secrets, remote writes, provisioning, sign-ins, or production credential commands. In an isolated local fixture with dummy values only, verify an unavailable first source selects the next one and an available but failing command stops resolution rather than falling back. Keep the fixture off shared cache and reporting infrastructure. Show the declared source order, commands, and sanitized outcomes; report checks you could not run.
:::

<!-- reference -->

This page assumes you have [declared a secret](/guide/security/secrets). You can read its value from a password manager, environment variable, command, or file.

## Recommended setup

Keep each credential in your team's password manager. Name the manager in the
`struo.star` at the root of your repository:

```starlark
secret_provider(
    name = "team",
    kind = "onepassword",
    settings = {"vault": "ci"},
)
```

Then point the secret at an item in it:

```starlark
registry = secret(
    "registry",
    source = secret_from_provider("team", "registry-token/credential"),
)
```

Laptops sign in through the manager's app. CI signs in with a machine login, such as
a service account token. You replace a credential in one place, and
nothing in the repository changes.

Add another source only for machines that can't reach the manager.

## How Struo picks a source

List several sources with `sources`. Struo uses the first one that is available on the
machine:

| Source | Available when |
| --- | --- |
| Environment variable | It is set, even to an empty value |
| Password manager or command | Its program is installed |
| File | The file exists |
| Per-machine override | Your own configuration has an entry for the secret |

If that source then fails, for example because the password manager is locked, Struo
stops with an error. It doesn't try the next one, so a broken setup never uses a
credential you didn't expect.

## Sources

### Password managers

Struo reads an item with the manager's own command-line tool, which must be installed
and signed in.

| Manager | `kind` | Item reference |
| --- | --- | --- |
| 1Password | `onepassword` | `item/field` |
| HashiCorp Vault | `vault` | `path#field` |
| AWS Secrets Manager | `aws_secrets_manager` | Name or ARN |
| Google Secret Manager | `gcp_secret_manager` | `name@version` |

Put a manager's options, such as its region or server address, inside
`settings`:

```starlark
secret_provider(
    name = "team",
    kind = "vault",
    settings = {"address": "https://vault.example.com"},
)
```

[Secret providers](/reference/manifest#secret-providers) lists the settings of each
kind.

### Environment variables

```starlark
secret_from_env("CI_REGISTRY_TOKEN")
```

Use this for CI services that provide their secrets as variables.

### Commands

```starlark
secret_from_command(
    ["/usr/bin/security", "find-generic-password", "-s", "registry", "-w"],
)
```

Struo uses what the command prints. This suits tools without their own entry above,
such as the macOS keychain or `gh auth token`. The command must finish within 30
seconds; set `timeout_seconds` to allow up to 300. Struo ignores programs that are
inside your repository.

If the command prints JSON, name the field that holds the value with `json_path`:

```starlark
secret_from_command(
    ["vault", "kv", "get", "-format=json", "ci/registry"],
    json_path = "data.data.token",
    version_json_path = "data.metadata.version",
)
```

The optional `version_json_path` names the field that holds the value's version, which
then appears in [access records](/guide/security/access-records#versions).

### Files

```starlark
secret_from_file("/etc/ci/registry.json", json_path = "token")
```

Give an absolute path outside your repository. Leave out `json_path` to use the whole
file. `version_json_path` works here too.

### Per-machine overrides

Let people keep a credential somewhere else, such as their own keychain, by listing
`secret_from_user_config()` first:

```starlark
registry = secret("registry", sources = [
    secret_from_user_config(),
    secret_from_provider("team", "registry-token/credential"),
])
```

Each person can then set a source in `~/.config/struo/config.toml`, under the secret's
name:

```toml
[secrets.registry]
source = { command = ["/usr/bin/security", "find-generic-password", "-s", "registry", "-w"] }
```

`source` holds one of `command`, `env`, or `file`. Machines without an entry use the
next source. An entry works only for a secret that lists `secret_from_user_config()`;
for any other secret it is an error.

## Next steps

- [Access Records](/guide/security/access-records): see which source each step used.
- [Secrets in the modules reference](/reference/modules/#secrets): the exact rules of
  each source.
