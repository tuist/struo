---
title: Build and lint discovered Dockerfiles without a target name
date: 2026-11-30
---

`struo build` and `struo lint` now select standalone targets discovered in the
workspace, including Dockerfile images. In a Dockerfile-only workspace, you no
longer need to pass the image target explicitly.
