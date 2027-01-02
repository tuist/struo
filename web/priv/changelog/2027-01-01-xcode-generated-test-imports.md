---
title: Run Xcode tests from generated Swift files
date: 2027-01-01
---

Xcode test bundles can now use Swift Testing on a clean checkout even when
only a script-generated file imports `Testing`. If the script later adds
XCTest cases, Struo runs both kinds of tests. For generated imports in a
library or framework, enable `ENABLE_TESTING_SEARCH_PATHS` in Xcode.
