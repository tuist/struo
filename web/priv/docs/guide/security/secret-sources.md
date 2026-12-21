# Secret Sources

The same build runs on your laptop, a teammate's laptop, CI, and the
environments where coding agents work, and each keeps credentials differently. A secret's sources list every place its value can
come from, so you declare it once and each machine finds its own way to the
value.

## How Struo picks a source

Struo goes through a secret's sources in order and uses the first one that's
available on the machine:

- an environment variable is available when it's set, even to an empty value;
- a password manager or a command is available when its program is installed;
- a file is available when it exists;
- a per-machine override is available when your configuration sets one.

When an available source fails, for example because your password manager is
locked or a variable is empty, the secret fails. Struo doesn't move on to the
next source, so a broken setup never quietly hands a step a different
credential from the one you expect.

## Recommended setup

Keep each credential in your team's password manager, declare it there once,
and let machines differ only in how they sign in to the manager:

```python
registry = secret(
    "registry",
    source = secret_from_provider("team", "ci/registry-token"),
)
```

A laptop signs in through the manager's app. CI signs in with the manager's
machine login, such as a 1Password service account token or HashiCorp Vault's
login for your CI provider. The declaration stays the same everywhere, and
rotating the credential happens in one place.

Add more sources only when some machines can't reach the manager, such as an
environment variable for a CI system that has its own secret store.

## Sources

### Password managers

Name your team's manager once in the root `struo.toml`, then point secrets at
items in it:

```toml
[secret_providers.team]
kind = "onepassword"
settings = { vault = "ci" }
```

```python
registry = secret(
    "registry",
    source = secret_from_provider("team", "registry-token/credential"),
)
```

Struo reads the item with the manager's own command-line tool, so that tool
must be installed and signed in on the machine. Moving to another manager
means changing this one entry, not every secret.

| Manager | `kind` | Item reference |
| --- | --- | --- |
| 1Password | `onepassword` | `item/field` |
| HashiCorp Vault | `vault` | `path#field` |
| AWS Secrets Manager | `aws_secrets_manager` | Name or ARN |
| Google Secret Manager | `gcp_secret_manager` | `name@version` |

Each manager's settings, such as an AWS region or a Vault address, are listed
in [Secret providers](/reference/manifest#secret-providers) in the manifest
reference.

### Environment variables

```python
secret_from_env("CI_REGISTRY_TOKEN")
```

Use this for CI systems that expose their secrets as variables, such as
GitHub Actions or Buildkite.

### Commands

```python
secret_from_command(
    ["/usr/bin/security", "find-generic-password", "-s", "registry", "-w"],
)
```

Struo runs the command and uses what it prints, which suits tools without a
built-in manager entry, such as the macOS keychain or `gh auth token`. The
command must finish within 30 seconds; pass `timeout_seconds` for up to 300.

When the command prints JSON, `json_path` picks the field that holds the
value, and `version_json_path` the field that holds its version, for
[access records](/guide/security/access-records#versions):

```python
secret_from_command(
    ["vault", "kv", "get", "-format=json", "ci/registry"],
    json_path = "data.data.token",
    version_json_path = "data.metadata.version",
)
```

### Files

```python
secret_from_file("/etc/ci/registry.json", json_path = "token")
```

Struo reads the whole file, or one string field of a JSON file with
`json_path`, and the value's version with `version_json_path`. The path must
be absolute.

### Per-machine overrides

Sometimes one person keeps a credential somewhere else, such as their own
keychain. A declaration can allow that by listing `secret_from_user_config()`
first:

```python
registry = secret("registry", sources = [
    secret_from_user_config(),
    secret_from_provider("team", "ci/registry-token"),
])
```

Each person then sets their own source in `~/.config/struo/config.toml`:

```toml
[secrets.registry]
source.command = [
    "/usr/bin/security", "find-generic-password", "-s", "registry", "-w",
]
```

Machines without an entry use the next source. Your configuration can only
choose a source for secrets whose declaration lists
`secret_from_user_config()`; an entry for any other secret is an error, so a
machine never swaps a credential the project didn't allow it to.

For every source's exact rules, see [Secrets](/reference/modules/#secrets) in
the modules reference.
