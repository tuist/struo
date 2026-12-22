---
title: Pin Rust dependencies with struo lock
date: 2026-12-22
---

`struo lock` pins every crate in your Cargo workspaces and writes one
small file per crate under `struo.lock/`. The first run imports the versions in your
`Cargo.lock`, and Struo does not need Cargo or `Cargo.lock` after that.

Builds use only the pinned versions. When your manifests ask for something else,
the build stops and tells you to run `struo lock`, which adds what is missing
and moves an existing pin only when it has to. `struo lock --update serde` moves
one crate, `struo lock --update` moves them all, and `struo lock --check` fails
in continuous integration when the pins are out of date.

Branches that change different crates touch different files, so they do not
conflict in Git the way they do in one shared lockfile. Rust is the first
ecosystem to use `struo.lock`.

Resolving a workspace also no longer fails with a repeated expansion error when
it needs more than 250 registry index files and then discovers more crates.

Struo also settles version conflicts in large workspaces instead of running out
of steps or memory. When two crates disagree about a third, it goes straight
back to the choices that caused the conflict and leaves unrelated crates alone.
