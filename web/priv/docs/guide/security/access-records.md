# Access Records

If a registry token leaks, check which build steps requested it. Search your session logs for `secret requested`, then look for the name you gave the token, such as `registry`.

You can trace requests only as far back as you keep logs. A step that reuses a cached result usually makes no request and leaves no access record.

::: cards
- checkup_list [Inspect a local access record](/reference/events/#message-secretaccessed): Check what a secret request records without exposing credentials.

  Read https://struo.run/docs-markdown/guide/security/access-records for the exact steps. Use a disposable local fixture with a harmless secret-bearing action and a dummy value, isolated from shared cache and live reporting. Keep changes local and reversible; use no real secrets, remote writes, provisioning, credential-store access, or shared fingerprint keys. Verify its local access record includes the secret name, requesting target and step, outcome, source kind, and fingerprint but not the dummy value. Inspect only the fixture's session log, not unrelated logs. Report sanitized fields, the log location, retention limits, and any checks you could not complete.
:::

<!-- reference -->

## Find the records on your computer

Every Struo command writes a log file, and the records are in it. Logs are in
`~/.local/state/struo/logs` on Linux and `~/Library/Logs/Struo` on macOS, where
Console.app also shows them. This lists every request for a secret on Linux:

```sh
grep -h "secret requested" ~/.local/state/struo/logs/*.log
```

Each record says:

- the secret's name, such as `registry`;
- the target and step that asked for it;
- whether Struo granted the request, found no available source, or failed to read the secret.

Only granted requests include the source kind (such as `env` for an environment
variable), the value's fingerprint and, when the source reports it, the version.

A record never contains the value. If Struo reuses a step's result, the step doesn't ask
for the secret and there is no record. The exception is a step that uses
[`secret_caching = "identity"`](/guide/security/secrets#reuse-a-steps-result), which
reads the secret every time.

Struo deletes old logs, and the records in them. It keeps the logs of the last 100
commands, up to 500 MB. For an audit trail, set `STRUO_LOG_RETAINED_SESSIONS` to a
higher number, copy the logs elsewhere, or [send the records to a
provider](#where-records-go).

## Fingerprints

A fingerprint identifies a value without revealing it, such as `hmac-sha256:9f2c…`.
With the same key, the same value has the same fingerprint. You can use it to
check which runs used a leaked credential.

By default each machine uses its own key. To compare
them across your team, give every machine the same key of at least 32 bytes. Name the
variable that holds it in `struo.star`:

```starlark
secret_fingerprints(key_env = "STRUO_SECRET_FINGERPRINT_KEY")
```

Protect the key like any other credential. Someone who has both the key and the
records can test guesses against them.

## Versions

Sources that version stored values let Struo record the version:

| Source | Version reporting |
| --- | --- |
| HashiCorp Vault | Struo records the stored value's version |
| AWS Secrets Manager | Struo records the stored value's version |

A command or file that returns JSON can report one too, with
[`version_json_path`](/guide/security/secret-sources#commands).

## Where records go

Records stay on the machine that made them unless your
[infrastructure provider](/guide/infrastructure/#available-providers) receives live run
reports and supports access records. Struo then sends each record to it, together with
the provider that supplied the value and the reason for a refusal. Your team can search
the records of every CI job and laptop in one place.

## Next steps

- [Secret Sources](/guide/security/secret-sources): move a credential into a password
  manager, so you can replace it in one place.
- [Run event protocol](/reference/events/#message-secretaccessed): see the record's
  format, if you operate a provider.
