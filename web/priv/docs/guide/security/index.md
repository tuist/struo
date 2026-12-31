# Security

Give a build step access to a private registry without putting a token in your project files. Declare the token as a secret. An ordinary script environment variable doesn't get the same protection.

::: cards
- checkup_list [Review build credential handling](/reference/modules/#secrets): Find ordinary variables that should use the secret contract.

  Read https://struo.run/docs-markdown/guide/security for the exact steps. Inspect this project's build declarations for credential handling without reading secret values, credential stores, or environment dumps. Draft local, reversible changes using secret names and placeholder source references only. Use no real secrets, remote writes, provisioning, publishing, or remote execution. Verify each proposed secret reaches only its intended local action, uses a documented caching policy, and is not passed through script headers or command arguments. Report the changed declarations, checks performed, and any behavior that needs a dummy-only local test later.
:::

<!-- reference -->

Most build steps need no credentials. Publishing a package needs a registry token, a release needs a signing key, and a private dependency needs a login. Struo can hand these credentials to a build step without keeping them in your repository, its cache, or its logs.

## How Struo keeps credentials safe

- You declare what a secret is for and where to find it, such as your team's
  password manager or a CI variable. The value never goes in the repository.
- Struo reads the value only on the machine that runs the step, when the step
  starts.
- A step that uses a secret never runs on a remote worker. You choose whether Struo
  may reuse its result.
- Struo shows `***` instead of the value in terminal output, logs, and error
  messages.
- Struo records which step used which secret, so you can trace a leaked credential.

[Secrets](/guide/security/secrets#give-a-secret-to-a-script) shows the difference
and what to do.

## Set it up

1. [Secrets](/guide/security/secrets): declare a secret and give it to a script.
2. [Secret Sources](/guide/security/secret-sources): read the value from a password
   manager, an environment variable, a command, or a file.
3. [Access Records](/guide/security/access-records): see what Struo records when a
   step uses a secret, and send the records to your infrastructure provider.

If a job builds code you don't trust, such as a pull request from a fork, also stop
it from writing to your shared cache. [Use Struo in CI](/guide/ci#give-ci-access)
shows how.
