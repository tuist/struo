# Access Records

When a credential leaks, or an auditor asks who can publish your releases, you
need to know where the credential went. Struo records every time a build step
asks for a secret, whether it got it or not, so you can answer that from the
record instead of from memory.

## What Struo records

Each record names:

- **the secret**, such as `registry`;
- **who asked**, such as the second step of building the `release` target;
- **the outcome**: granted, unavailable on this machine, or failed;
- **where the value came from**, such as the `team` password manager;
- **which value it was**: its fingerprint, and its version when the source
  reports one;
- **why it was refused**, if it was, such as `CI_REGISTRY_TOKEN` is not set.

A record never contains the value. A step whose result Struo reuses asks for
nothing and leaves no record, unless it reuses results by
[identity](/guide/security/secrets#reuse-a-steps-result), which reads the
secret to find the result.

## Fingerprints

A fingerprint identifies a value without revealing it, such as
`hmac-sha256:9f2c…`. The same value always has the same fingerprint, so you
can tell when a credential was rotated and which machines still use the old
one. After a leak, fingerprinting the leaked value finds every run that used
it.

Struo computes the fingerprint with a key. Without the key, nobody holding
the records can test a guess against them. To make fingerprints match across
your team's machines, give them all the same key, at least 32 bytes, and name
the variable that holds it in the root `struo.toml`:

```toml
[secret_fingerprints]
key_env = "STRUO_SECRET_FINGERPRINT_KEY"
```

A machine where that variable isn't set uses its own key, created the first
time it needs one and kept in Struo's state directory. Its records say that
the fingerprint only matches on that machine.

## Versions

Some password managers number each value they store. Struo records that
version when it reads the value in the same call: HashiCorp Vault and AWS
Secrets Manager report it. A command or file source that returns JSON can
report one too, with `version_json_path`; see
[Secret Sources](/guide/security/secret-sources#commands).

## Where records go

**On your machine**, each run's records are in its session log, next to the
rest of what Struo did in that run. Session logs live in
`~/Library/Logs/Struo` on macOS, where Console.app shows them, and in
`~/.local/state/struo/logs` on Linux.

**On your infrastructure provider**, records travel with the run's live
events. When your [infrastructure provider](/guide/infrastructure#available-providers)
receives live run reports and says it can store these records, Struo sends
each one to it; a provider that doesn't receives nothing new. Your team can
then search every machine's records in one place: every run, CI job, and
laptop that used the registry token, which step used it, and which value. A
provider that holds the shared fingerprint key can also match a leaked value
to those records.

The [run event protocol](/reference/events/#message-secretaccessed) describes
the record, for providers that want to store it.
