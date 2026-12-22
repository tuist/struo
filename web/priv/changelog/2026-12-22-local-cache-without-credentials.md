---
title: Builds without cache credentials use the local cache
date: 2026-12-22
---

A machine with no credential for its cache no longer fails a build. Struo
warns once and uses only the local cache when nobody has signed in to Tuist or
the sign-in has expired, when a credential variable that an HTTP cache or
REAPI service names is unset, when no workload identity is available, or when
the AWS chain finds no credentials and no profile is named. A teammate who has
not signed in yet, or a pull request from a fork, still builds. Remote execution still needs the credential, and a
credential the service rejects still fails the command.

Read the [cache provider contract](/reference/infrastructure/cache#struo-adapter-responsibilities)
for how providers tell a missing credential from a rejected one.
