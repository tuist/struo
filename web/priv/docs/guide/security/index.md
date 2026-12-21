# Security

Most build steps need no credentials, but some do: publishing a package needs
a registry token, a release needs a signing key, and a private dependency
needs a login. Whoever
holds a publish token can ship a release in your name, so these credentials
are the most sensitive thing a build touches. Struo lets a build use them
without keeping them in your repository, its cache, or its logs, and records
every time a build step uses one.

## How Struo keeps credentials safe

- **You declare a secret; you never write its value.** A declaration says
  what the secret is for and where its value can come from, such as your
  team's password manager or a CI variable. The value stays where you
  already keep it.
- **Struo reads a value only on the machine that needs it, when it needs
  it.** A step that never runs never reads its secrets.
- **A credential never travels with a result.** A step that uses a secret
  runs on the machine that read it, and Struo reuses its result only in the
  way you choose: never, only on that machine, or only for someone with the
  same credential.
- **Struo hides the value in everything it shows or keeps.** Terminal output,
  logs, failure messages, and saved output show `***` instead.
- **Every use is recorded.** Struo records which step asked for which secret
  and where the value came from, so after an incident you can trace exactly
  where a credential went.

## Set it up

Read these in order:

1. [Secrets](/guide/security/secrets) shows how to declare a secret and give
   it to a build step.
2. [Secret Sources](/guide/security/secret-sources) covers where a value can
   come from: a password manager such as 1Password or HashiCorp Vault, an
   environment variable, a command, or a file, and how each machine finds its
   own way to the value.
3. [Access Records](/guide/security/access-records) explains what Struo
   records each time a secret is used, and how to send those records to your
   infrastructure provider.
