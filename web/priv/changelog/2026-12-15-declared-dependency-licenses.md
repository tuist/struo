---
title: Report declared dependency licenses
date: 2026-12-15
---

Struo can report declared licenses alongside resolved dependency inventories
when an infrastructure provider advertises declared-license support. Cargo
package metadata and npm lock entries supply declarations for their exact
resolved sources and versions, including private packages.

Reports preserve expressions such as `MIT OR Apache-2.0` and include the metadata
locator. Missing declarations remain **Not reported**. Struo does not infer
licenses from files, check license compliance or fail builds on license policy.
