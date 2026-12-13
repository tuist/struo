# Correctness check for 2026-12-13-main-0a9226d1

One round of every scenario on regex with the same binaries as
[`../2026-12-13-main-0a9226d1/`](../2026-12-13-main-0a9226d1/), run after the
timed run to check what each tool built. Its timings are not used anywhere:
the orb was about twice as slow during this run.

Every build ran `regex-cli find match meta -p a+ -y xaaay` and hashed its
output without the phase-timing lines. All 17 builds, from Cargo, Struo, the
earlier Struo, and Bazel, cold and restored from each shared cache, exited 0
with the same hash (`e94ade48666501cdd980faaf0cf07427dc1ba35256eef2b991aa602d5fec3e22`),
which a plain `cargo build -p regex-cli` binary also produces.
