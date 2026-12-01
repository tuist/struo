---
title: Link Swift framework dependency archives on demand
date: 2026-12-01
---

Swift-only Apple frameworks now load dependency archive members only when
needed, just like mixed-language frameworks. This avoids duplicate symbol
errors from unused archive members. Dependencies marked `alwayslink` are
still force-loaded.
