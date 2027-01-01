# Secrets

Give a publishing script a registry token without putting the token in your repository. Declare it as a secret and pass it to the publish step by name, such as `REGISTRY_TOKEN`.

Struo reads the value only on the machine that runs the step, hides it in logs, and
records which step used it. Steps that use secrets always run locally. Keep the token out of files the script writes, because Struo can't hide it there.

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
[target](/guide/concepts#target) instead, with a small [target kind](/guide/syntax#write-your-own-target-kind)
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
outputs: default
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

A secret has a name and one or more places to find its value. Use `source` for one place, as above, or `sources` for a list:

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

::: warning Use a different variable in each file
If two files that define target kinds both call their variable `registry`, Struo uses the last
one it loaded in both, and a step can receive the wrong credential. The same happens with
functions such as `_publish_impl`. Give each one a name that no other file uses.
:::

## What happens when the step runs

- Struo reads each secret once, when the first step that needs it starts. If no
  step needs it, Struo never reads it.
- The step runs on your machine. If you ask for remote execution, Struo stops with an
  error instead of sending the value away.
- Struo replaces the value with `***` in everything the step prints, including common
  encodings such as base64. The last few characters of an encoded value can stay visible, and
  so can a part of the value printed on its own. Struo can't hide it in files the step writes, so don't
  write the value to a file you keep.
- Struo [records](#see-which-steps-used-a-secret) that the step used the secret.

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
[shared fingerprint key](#fingerprints).

## Rules Struo enforces

- Pass a secret as a whole environment variable. You can't put it in a command's
  arguments, where other programs could read it, or inside a longer value.
- Don't send the step's output to a file with `stdout` or `stderr`. Struo can only
  hide the value in output it handles itself.
- Use values of at least 8 bytes. Struo can't hide shorter ones reliably and refuses
  them.
- Don't use a variable name that starts with `LD_` or `DYLD_`.

If a job builds code you don't trust, such as a pull request from a fork, also stop it
from [writing to your shared cache](/guide/ci#give-ci-access).

## See which steps used a secret

If a credential leaks, you need to know where it was used. Struo writes a record each time a
step asks for a secret, and the log file of every command keeps them. On Linux the logs are in
`~/.local/state/struo/logs`, or in `struo/logs` under `XDG_STATE_HOME` if you set that variable:

```sh
grep -h "secret requested" ~/.local/state/struo/logs/*.log
```

On macOS they are in `~/Library/Logs/Struo`, where Console.app also shows them.

A record has the secret's name, the target and step that asked for it, and whether Struo
granted the request, found no source or failed to read one. A granted request also names the
kind of source and gives the value's fingerprint. The value itself is never written.

A step whose result comes from the cache doesn't ask for its secret, so it leaves no record.
Steps with `secret_caching = "identity"` are the exception, because they read it every time.

Struo keeps the logs of the last 100 commands, up to 500 MB. To look further back, set
`STRUO_LOG_RETAINED_SESSIONS` to a higher number or copy the logs elsewhere.

### Fingerprints

A fingerprint, such as `hmac-sha256:9f2c…`, identifies a value without revealing it. The same
value gives the same fingerprint, so you can search for the runs that used the leaked one.

Each computer makes fingerprints with its own key. To compare them across your team, give
every computer the same key of at least 32 bytes and name the variable that holds it in
`struo.star`:

```starlark
secret_fingerprints(key_env = "STRUO_SECRET_FINGERPRINT_KEY")
```

Protect that key like any other credential. Someone who has the key and the records can test
guesses against them.

### Versions

HashiCorp Vault and AWS Secrets Manager number the values they store, and Struo adds that
version to the record. A command or file that returns JSON can report one too, with
[`version_json_path`](/guide/security/secret-sources#commands).

### Where records go

Records stay on the computer that made them, unless your
[infrastructure provider](/guide/infrastructure/#available-providers) receives live run
reports and supports access records. Then your team can search the records of every CI job
and laptop in one place.

## Next steps

- [Secret Sources](/guide/security/secret-sources): read the value from your
  password manager.
- [Run event protocol](/reference/events/#message-secretaccessed): the format of an access
  record, if you operate a provider.
- [Secrets in the modules reference](/reference/modules/#secrets): every option of
  `secret` and `run_action`.
