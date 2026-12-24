---
title: Build graphs from your own program
date: 2026-12-24
---

Programs can now build a graph through the [Struo SDKs](/guide/sdk/) for Rust, Node.js, Ruby,
Swift, and C. Describe the targets in your program's language, or use the ones a project declares.
Struo builds them on the program's machine or on a remote execution provider, while your program
follows progress and can stop the build. Targets have the same cache keys as in `struo.star`, so
programs and the command line reuse each other's results.

The new [Elixir SDK](/guide/sdk/elixir) does the same for Elixir services. It ships a prebuilt native
library, so you don't need Rust. Builds never block the schedulers of the virtual machine, and one
stops when the process that started it exits.

A program can also [pass its infrastructure while it runs](/reference/sdk#infrastructure-at-run-time):
the address of a server, its credentials, and which provider caches results or runs commands. It
overrides what the project declares, so one service can use a different server or token for each customer.

Every SDK outside the browser can also shrink its local cache now. Ruby and Swift gained remote commands
and directory storage, and the storage methods of the JavaScript package no longer block the event
loop in Node.js.

Errors now have a [kind](/reference/sdk#error-kinds), such as `unavailable` or `not_found`, so a Ruby,
Node.js, or C program can tell an outage from a mistake without reading the message.
