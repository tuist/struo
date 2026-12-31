---
title: Link Swift packages through Xcode frameworks without sources
date: 2026-12-31
---

Struo now builds a dynamic framework whose only code comes from Swift
packages built from source in Link Binary With Libraries. Clients can import the
package module without linking a second copy into the app.

Xcode builds also preserve each package’s declared deployment target so
Swift includes the compatibility libraries it needs.
