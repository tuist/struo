---
title: Report selected build dependencies to infrastructure providers
date: 2026-12-14
---

Struo can report selected dependencies and exact versions when an infrastructure
provider advertises dependency-inventory support. Cargo, JavaScript lockfiles,
Gradle/Maven, Mix, settled SwiftPM selections, Go import closures and Zig packages
supply inventories, including transitive dependencies and cached builds. Private
sources remain distinct without sending their URLs or local paths.

Verified public crates.io, npm, Maven Central, Hex and eligible Go modules include
coordinates that a provider can use for OSV vulnerability lookups. SwiftPM and Zig
currently report native identities without public advisory coordinates.
Providers must implement inventory ingestion and scanning before showing
findings. Struo does not query OSV or fail builds on
vulnerabilities in this release. Incomplete reports and unsupported lookups must
remain distinct from a completed scan with no known matches.
