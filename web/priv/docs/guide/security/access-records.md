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
- **why it was refused**, if it was, such as `CI_REGISTRY_TOKEN` is not set.

A record never contains the value. A step that comes from the cache or never
runs asks for nothing and leaves no record.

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
laptop that used the registry token, and which step used it.

The [run event protocol](/reference/events/#message-secretaccessed) describes
the record, for providers that want to store it.
