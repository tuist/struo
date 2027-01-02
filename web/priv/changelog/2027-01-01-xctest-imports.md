---
title: Run XCTest cases alongside Swift Testing with scoped or split imports
date: 2027-01-01
---

On macOS, Struo could report success after running only the Swift Testing
cases in a mixed bundle. Struo now recognizes `import class XCTest.XCTestCase`
and imports with comments, line breaks or backticks around the module name.
It runs both sets of tests through Xcode’s test host.
