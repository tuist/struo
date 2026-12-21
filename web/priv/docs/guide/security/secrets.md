# Secrets

Declare each credential once, by what it's for, and list where its value can
come from. Struo reads the value only on the machine that needs it, when it
needs it. The value never appears in your manifests, and nothing that prints
or records a declaration shows it.

A declaration names a secret and its sources in order. On each machine, Struo
uses the first source that's available there:

```python
forge_write = secret("forge-write", sources = [
    secret_from_provider("team", "struo-bot/token"),
    secret_from_env("STRUO_FORGE_WRITE"),
])
```

On a CI runner signed in to your secrets manager, the first source answers.
On a machine that only has `STRUO_FORGE_WRITE` set, the second one does. You
write the declaration once and every machine finds its own way to the value.

## Read secrets from your team's manager

If your team keeps credentials in 1Password, HashiCorp Vault, AWS Secrets
Manager, or Google Secret Manager, declare the manager once in the root
`struo.toml`:

```toml
[secret_providers.team]
kind = "onepassword"
settings = { vault = "ci" }
```

Secrets then name items in it with `secret_from_provider("team", ...)`.
Struo reads the item with the manager's own command-line tool, such as `op`
for 1Password, so that tool must be installed and signed in on the machine.
Moving to another manager means changing this entry, not every secret.
[Secret providers](/reference/manifest/#secret-providers) lists each kind,
its reference format, and its settings.

## Use a different source on your machine

Sometimes one machine needs its own source, such as your laptop's keychain
while CI reads the team's manager. List `secret_from_user_config()` in the
declaration where that override may apply:

```python
forge_write = secret("forge-write", sources = [
    secret_from_user_config(),
    secret_from_provider("team", "struo-bot/token"),
])
```

Then set the source for that machine in `~/.config/struo/config.toml`:

```toml
[secrets.forge-write]
source = { command = ["/usr/bin/security", "find-generic-password", "-s", "struo-bot", "-w"] }
```

Machines without the entry skip it and use the next source. Your user
configuration can only override secrets whose declaration lists
`secret_from_user_config()`. An entry for any other declared secret is an
error, so a machine never silently swaps a credential the project didn't
allow it to.

## Give a secret to a build step

A target kind passes a secret to the command that needs it, such as a publish
step, through `run_action`:

```python
def _publish(ctx):
    receipt = declare_output("receipt")
    run_action(
        argv = ["publish", "--registry", "https://registry.example.com"],
        secrets = {"REGISTRY_TOKEN": registry},
        outputs = [receipt],
        cacheable = False,
    )
    return {}
```

The command sees the value as `REGISTRY_TOKEN`. Struo reads it when the step
starts, once per run however many steps use it, and replaces it with `***`
in the output Struo shows you. A step that uses a secret always runs and
never stores its result in the cache, because the cache can't tell one
credential from another. It also runs on the machine that read the value,
never on a remote worker.

Each time a step receives a secret, Struo records which step it was, which
secret, and which kind of source the value came from. When your run events
go to a server that records secret access, such as Tuist, that record goes
there too, so you can later answer who used which credential, and where.

## What Struo refuses

- **A broken source never falls back.** If a source is available but fails,
  for example an expired manager session or a value shorter than 8 bytes, the
  secret fails. Struo doesn't quietly try the next source, so you never end up
  on a different credential than you expect.
- **Nothing from the repository runs.** Struo looks up a command's program,
  and any program that command starts by name, on a `PATH` with the
  repository's directories removed. A `bin/op` committed to the repository
  never runs, even when your shell puts `bin` on `PATH`.
- **Files must live outside the repository.** A file source inside the
  workspace is refused.
- **Commands are bounded.** A command must finish within its timeout, 30
  seconds by default and at most 300, and print at most 64 KiB.

## Where values never go

A declaration holds a secret's name and sources, never its value, so printing
one shows only `secret("forge-write")`. Error messages name the secret and the
source that failed, never the value. When Struo records that a secret was
read, the record names the secret, the kind of source, and the provider, and
holds no value.

See [Secrets](/reference/modules/#secrets) in the modules reference for
every source and its exact rules.
