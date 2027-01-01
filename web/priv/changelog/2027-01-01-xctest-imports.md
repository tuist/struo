---
title: Run XCTest cases alongside Swift Testing with split or escaped imports
date: 2027-01-01
---

On macOS, Struo could report success after running only the Swift Testing
cases in a mixed bundle. Struo now recognizes XCTest imports even when the
module name appears on the next line or inside backticks, and runs both
sets of tests through Xcode’s test host.
