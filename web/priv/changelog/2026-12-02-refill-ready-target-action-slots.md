---
title: Less waiting between independent build actions
date: 2026-12-02
---

Independent actions within a target can now start as soon as a slot frees up,
without waiting for a slower sibling in the same batch. Actions that must stay
ordered or need restored inputs still wait for earlier work to finish.
