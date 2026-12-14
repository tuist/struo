---
title: REAPI and HTTP caches add an auth table with OpenID Connect
date: 2026-12-13
---

`reapi` and `http_cache` infrastructures now configure authentication under an
`auth` table (`[infrastructures.<name>.auth]` or `auth = { ... }`) with
`kind = "bearer"`, `"basic"`, or `"oidc"`, replacing the flat `token_env`,
`username_env`, and `password_env` fields.

With `kind = "oidc"`, CI jobs and agent sandboxes authenticate with the
short-lived OpenID Connect token their environment issues instead of a stored
API key. Struo requests the token for the service's audience on GitHub Actions,
in Amp orbs, or from `STRUO_OIDC_TOKEN`, and renews it before it expires.
Setting `authorization_server` trades the token for an access token using the
standard OAuth JWT bearer grant, which Workload Authorization Grants use, or
OAuth token exchange.
