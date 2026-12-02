---
title: Faster graph loading on macOS
date: 2026-12-02
---

Struo no longer waits for a polling tick after short-lived host commands exit on macOS. This makes graph queries and build startup faster for projects that run many such commands during resolution.
