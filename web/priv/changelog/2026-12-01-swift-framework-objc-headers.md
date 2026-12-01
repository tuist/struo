---
title: Expose Swift framework APIs to Objective-C
date: 2026-12-01
---

Swift-only Apple frameworks now include their generated Objective-C interface
header. Objective-C targets that depend on the framework can import it without
adding a header search path. When importing a Swift-only Xcode framework,
Struo honors custom header names and explicit opt-outs.
