---
title: Less waiting around the compiler on large Rust edits
date: 2027-01-01
---

After an edit to a large crate, Struo compressed the new library into the
local cache before the build ended. On Linux it now does that in the background
once the build is over. Undoing an edit still restores the earlier library,
unless you built again before Struo had stored it.

Struo also starts the compiler sooner. Editing a crate that has a build script
no longer makes Struo check every dependency one by one when the script
doesn't read the edited file. After a full build, Struo checks the files it
wrote in the background, so your first edit doesn't wait for that.
