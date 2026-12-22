---
title: Struo signs in with your Tuist CLI session
date: 2026-12-22
---

If you have signed in with `tuist auth login`, Struo now uses that session for
the Tuist cache, live run reports, and artifact publication, so you no longer
need a second login. `struo auth login` now signs in the same way as
`tuist auth login`, with a short code you check in the browser, and keeps the
session in the same place, so one sign-in serves both tools with your full
project permissions. `struo auth logout` signs both out of that server.

Struo refreshes the session under the same lock as every other Tuist client,
so the two tools never spend the same refresh token. A session the server has
rejected is skipped, and Struo falls back to its own login.

Automation signs in the same way as the Tuist CLI too. Struo exchanges a
runner's identity token only where the runner offers one, accepts
`TUIST_OIDC_TOKEN` and `TUIST_OIDC_ACCOUNT`, keeps the resulting session in the
shared file, and renews it by exchanging again when it expires. It also accepts
the older `TUIST_CONFIG_TOKEN` and `TUIST_CONFIG_CLOUD_TOKEN` names for
`TUIST_TOKEN`.

When live reporting is refused, Struo now says why the server may have
refused it, instead of a generic authentication error: an expired session, an
unknown project, or a credential that cannot create runs in the project.

Read [Tuist authentication](/docs/guide/infrastructure/tuist#authentication)
for details.
