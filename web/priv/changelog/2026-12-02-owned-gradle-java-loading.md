---
title: Load supported Gradle Java graphs without Gradle
date: 2026-12-02
---

Struo now loads supported single-project Java Gradle declarations directly from Groovy and Kotlin DSL scripts. Loading no longer invokes Gradle or Java. Native `javac` compilation remains supported after the compile classpath settles.

The bounded reader preserves supported settings repository policies, Java configuration inheritance and callbacks, dependency requirements and compiler options. Unsupported plugins, including Kotlin and Android plugins mixed with Java, and multiproject builds produce explicit diagnostics instead of partial Java graphs. This is not the complete Gradle build lifecycle or a general Groovy/Kotlin interpreter.

See the [Gradle workspace reference](/reference/prelude/gradle_workspace) for the supported configuration surface and limits.
