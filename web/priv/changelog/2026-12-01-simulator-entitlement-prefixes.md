---
title: "Simulator entitlement prefixes"
date: 2026-12-01
---

Simulator apps now expand `$(AppIdentifierPrefix)` and `$(TeamIdentifierPrefix)`
in their entitlements as Xcode does. Keychain access groups keep the development
team prefix, or Xcode's `FAKETEAMID.` simulator prefix when no team is set, and
the app's `application-identifier` uses the same prefix.
