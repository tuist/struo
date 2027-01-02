---
title: Misspelled and unsupported attributes now stop the build
date: 2027-01-02
---

Projects with misspelled or unsupported attributes will stop building when you
update. Struo 4.14.0 warns about these attributes and still builds. Earlier
versions usually ignore them.

To find them before you update, run this in your project:

```bash
struo query validate-workspace
```

It lists every mistake and suggests a repair. Fix the attribute or remove it. A
build fails when a target sets:

- an attribute its kind doesn't declare, such as a misspelled name
- an attribute Struo declares but doesn't support yet, such as `rpath` on
  `rust_library`, even when you set it to its default
- a value of the wrong type, or one the kind doesn't accept
