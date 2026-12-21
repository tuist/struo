# Secrets

A secret is a credential a build step needs, such as the token a release
step uses to publish to your package registry. You declare it once, by what
it's for, and give it to the steps that need it. The value never appears in
your project: anything that prints or saves a declaration shows only its
name, such as `secret("registry")`.

## Declare a secret

Declare a secret in a Starlark module with a name and the places its value can
come from:

```python
registry = secret("registry", sources = [
    secret_from_provider("team", "ci/registry-token"),
    secret_from_env("CI_REGISTRY_TOKEN"),
])
```

The name is lowercase and says what the secret is for. Struo tries the
sources in order on each machine and uses the first one available there:
here, the team's password manager, and otherwise a `CI_REGISTRY_TOKEN`
variable. With a single place, write `source = ...` instead of `sources`.
[Secret Sources](/guide/security/secret-sources) covers every kind of source
and how to pick them.

Declaring a secret reads nothing. Struo reads the value only when a step that
uses it starts.

## Give it to a build step

In the same module, the [target kind](/guide/graph/starlark#write-your-own-target-kind) that runs the
step passes the secret to its command as an environment variable:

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

The `publish` command reads the value from `REGISTRY_TOKEN`, as it would from
any variable you set yourself.

## What happens when the step runs

- **Struo reads the value when the step starts.** It reads each secret at
  most once per run, however many steps use it, and not at all when no step
  that uses it runs.
- **The step always runs.** Its result depends on a credential the cache
  can't see, so Struo never stores it in the cache or reuses a cached one.
  That's why the step must say `cacheable = False`.
- **The step runs on your machine.** If the target is set to run on a remote
  execution provider, Struo stops with an error instead of sending the value
  there.
- **Struo hides the value.** Wherever the step's output appears, in your
  terminal, in a failure message, in logs, or in the output Struo keeps for
  later, the value and its common encodings, such as base64, show as `***`.
- **Struo records the hand-over.** See
  [Access Records](/guide/security/access-records).

## Rules Struo enforces

- **A secret is a whole environment variable.** It can't go into a command's
  arguments, which other programs on the machine can read and which appear in
  run reports, or into part of a longer value.
- **One name means one credential.** Every step in a build that uses a secret
  must declare it with the same sources. Struo refuses a build where the same
  name points to two different places.
- **Values must be at least 8 bytes.** Struo can't reliably hide shorter
  values, so it refuses them.
- **Dynamic loader variables are off limits.** A secret can't use a variable
  name starting with `LD_` or `DYLD_`.

For the exact behavior of `secret`, each source, and `run_action`, see
[Secrets](/reference/modules/#secrets) in the modules reference.
