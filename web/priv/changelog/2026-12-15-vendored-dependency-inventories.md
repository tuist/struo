---
title: Include vendored Go modules and Zig source archives in dependency reports
date: 2026-12-15
---

Explicit Go vendor dependency sets now report their module names and resolved
versions to infrastructure providers that support dependency inventories.
Reports preserve replacement module identities and leave local replacements
unversioned.

Manually vendored Zig dependency graphs now retain selected source-only
archives, including archives used by transitive packages. These archives appear
in the inventory without becoming Zig modules.

Both paths retain native source identities without guessing public vulnerability
coordinates. An unscanned package does not mean a package has no vulnerabilities.
