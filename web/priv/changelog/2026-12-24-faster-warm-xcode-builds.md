---
title: Faster rebuilds of large Xcode apps
date: 2026-12-24
---

Struo now rebuilds large Xcode projects faster than `xcodebuild` when little or
nothing changed. We measured both on the same Mac with an app that has 300
frameworks:

| Build | Xcode | Struo |
| --- | ---: | ---: |
| Nothing changed | 3.6 s | 2.0 s |
| One file changed in the app | 4.6 s | 3.2 s |
| One file changed in the framework that all others use | 4.2 s | 2.9 s |

Two changes made the difference. Struo no longer restores intermediate files
from the cache when the steps that read them are cached too. And, like Xcode, it
links against a list of each framework's exported symbols, so a change inside a
framework relinks only that framework.

Clean builds of the same app are still slower than Xcode, and writing those
symbol lists adds about 4% to them.
