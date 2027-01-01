# Secrets

Give a publishing script a registry token without putting the token in your repository. Declare it as a secret and pass it to the publish step by name, such as `REGISTRY_TOKEN`.

Steps that use secrets run locally. Keep the token out of files the script writes, because Struo can't hide it there.

::: cards
- checkup_list [Try a dummy secret](/reference/modules/#secrets): Check that the step gets the value and Struo hides it in captured output.

  Read https://struo.run/docs-markdown/guide/security/secrets for the exact steps. Inspect the intended secret-bearing target, but do not run its publishing script. In a disposable local fixture, replace the side effect with a harmless command and supply a dummy value of at least eight bytes. Keep changes local and reversible. Use no real secrets, remote writes, provisioning, publishing, or remote execution, and isolate the fixture from shared cache and live reporting configuration. Verify the dummy value is redacted in captured output, the action refuses to start when its source is unavailable, and its caching policy follows the documented contract. Report commands and sanitized results, not credential values.
:::

<!-- reference -->

## Give a secret to a script

Say `scripts/publish.sh` needs a token to upload `build/site.tar.gz`. Other programs
can see command arguments, so use the shell's built-in `printf` to send the
authorization header to `curl` through standard input:

```sh
#!/bin/sh
set -eu
printf 'Authorization: Bearer %s\n' "$REGISTRY_TOKEN" |
  curl --fail --header @- --upload-file build/site.tar.gz https://registry.example.com/site.tar.gz
```

`# struo` headers in a script can't ask for a secret. Run the script from a
[target](/guide/concepts#target) instead, with a small [target kind](/guide/graph/starlark#write-your-own-target-kind)
that you copy once. Save this as `release/publish.star`:

```starlark
registry = secret("registry", source = secret_from_env("CI_REGISTRY_TOKEN"))

def _publish_impl(ctx):
    run_action(
        argv = ["bash", ctx["attr"]["script"]],
        inputs = [ctx["attr"]["script"], "build/site.tar.gz"],
        secrets = {"REGISTRY_TOKEN": registry},
        cacheable = False,
    )
    return {"label_id": ctx["label"]["id"]}

publish_script = target_kind(
    docs = "Runs a script that publishes a release.",
    attrs = [attr("script", "string", required = True, docs = "Path of the script from the workspace root.")],
    verbs = [verb("run", ["default"])],
    impl = _publish_impl,
)
```

The first line declares the secret: its name is `registry`, and its value is in the
`CI_REGISTRY_TOKEN` variable. `secrets` passes it to the script as
`REGISTRY_TOKEN`. `cacheable = False` makes the script run every time.

Load it in `struo.star` and add a target that uses it:

```starlark
load("release/publish.star", "publish_script")

publish_script(name = "publish", script = "scripts/publish.sh")
```

Before publishing, create `build/site.tar.gz` under the workspace root and replace
the example URL with your registry's upload URL. To keep the token out of shell
history, set `CI_REGISTRY_TOKEN` through your credential manager or CI secret
settings. Then run:

```sh
struo run publish
```

```text
struo: run publish (publish_script) cache bypass, exit=0
```

`exit=0` means the script succeeded. Struo shows what the script printed only when it
fails.

The script starts in the root of the repository and sees only the variables you
pass. To add others, such as `PATH`, use `env = {"NAME": "value"}` in `run_action`.

If the output contains the token, Struo shows `***` instead. If the variable isn't set, the
script doesn't start:

```text
struo: secret `registry` has no available source on this machine; `CI_REGISTRY_TOKEN` is not set
```

::: warning Don't pass a credential with `# struo env`
`# struo env "TOKEN"` does pass a variable to a script, but Struo treats it as an
ordinary setting. If the script prints the value, Struo saves that output in the
cache and uploads it to your shared cache, even with `# struo uncached`.
:::

## Declare a secret

A secret has a name and one or more places to find its value:

```starlark
registry = secret("registry", sources = [
    secret_from_provider("team", "registry-token/credential"),
    secret_from_env("CI_REGISTRY_TOKEN"),
])
```

Struo uses the first place that is available on each machine. Here that is the
team's password manager, and otherwise the variable.
[Secret Sources](/guide/security/secret-sources) covers every kind.

Write the name in lowercase and say what the secret is for. If several targets use
the same name, give it the same sources everywhere. Struo refuses a build where one
name means two credentials.

## What happens when the step runs

- Struo reads each secret once, when the first step that needs it starts. If no
  step needs it, Struo never reads it.
- The step runs on your machine. If you ask for remote execution, Struo stops with an
  error instead of sending the value away.
- Struo replaces the value with `***` in everything the step prints, including common
  encodings such as base64. It can't do that in files the step writes, so don't
  write the value to a file you keep.
- Struo [records](/guide/security/access-records) that the step used the secret.

## Reuse a step's result

Some steps with a secret give the same result every time, such as downloading a
private package at a fixed version. Set `secret_caching` so Struo can reuse it, and
remove `cacheable = False`:

```starlark
run_action(
    argv = ["fetch", "--version", "2.3.4"],
    secrets = {"REGISTRY_TOKEN": registry},
    secret_caching = "local",
    outputs = [package],
)
```

| `secret_caching` | When Struo reuses the result | Use it for |
| --- | --- | --- |
| `"never"` (default) | Never. The step must set `cacheable = False`. | Publishing and other steps you run for their effect. |
| `"local"` | On this machine, whichever credential was used. Struo never shares the result. | Downloads that are the same for everyone with access. |
| `"identity"` | Only with the same credential. | Results that depend on the credential, such as signing. |

With `"identity"`, Struo reads the secret on every run to check that it is the same.
Results reach other machines only when your team sets a
[shared fingerprint key](/guide/security/access-records#fingerprints).

## Rules Struo enforces

- Pass a secret as a whole environment variable. You can't put it in a command's
  arguments, where other programs could read it, or inside a longer value.
- Don't send the step's output to a file with `stdout` or `stderr`. Struo can only
  hide the value in output it handles itself.
- Use values of at least 8 bytes. Struo can't hide shorter ones reliably and refuses
  them.
- Don't use a variable name that starts with `LD_` or `DYLD_`.

## Next steps

- [Secret Sources](/guide/security/secret-sources): read the value from your
  password manager.
- [Access Records](/guide/security/access-records): find out where a credential was
  used.
- [Secrets in the modules reference](/reference/modules/#secrets): every option of
  `secret` and `run_action`.
