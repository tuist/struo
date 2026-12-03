---
title: Xcode test bundles find a host application renamed by its configuration
date: 2026-12-03
---

A unit test bundle names its host through `TEST_HOST`, such as
`$(BUILT_PRODUCTS_DIR)/Reader.app/Reader`. Struo matched that bundle name only
against application target names and product references, so a project with a
macOS target called `Reader` and an iOS target called `Reader-iOS` whose
`PRODUCT_NAME` is `Reader` attached the iOS tests to the macOS application.
Struo now also matches the `PRODUCT_NAME` an application's build configuration
declares, and the test bundle's own target dependency picks between
applications that produce the same bundle name.
