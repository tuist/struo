---
title: Nx tasks accept numbers and booleans in env
date: 2027-01-02
---

An Nx task with a number or a boolean in its `env` option, such as `"PORT": 3000`,
stopped the build until you put the value in quotes. Struo now passes the value to
the command as text, as Nx does.
