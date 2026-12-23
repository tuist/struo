# Cargo build-script admission on a 2 GiB budget

These are admission and invalidation checks, not warm speed measurements.

## Reduced fixture

Linux x86_64, Rust and Cargo 1.99.0. Use a standalone Cargo package named
`cc-serial-control` with a build dependency aliased to `native_cc`:
`{ package = "cc", version = "=1.2.65", default-features = false }`.
The lockfile SHA-256 is
`309d9175a1dce563865b5df8436390867e5a48d93207a1ea922464e79f000878`.
The build script compiles `answer.c` with
`native_cc::Build::new().file("answer.c").compile("answer")` and prints
`cargo::rerun-if-changed=answer.c`. The binary calls the linked C function
and prints its result. `cargo tree --offline --locked -e features` showed
`cc` without `parallel`.

Build with local cache and execution:

```sh
struo --cpu-limit 2 --memory-limit 2GiB build cargo_cc_serial_control_bin_cc_serial_control --quiet
```

The native seed failed under the default job setting: the build script's
2,147,483,648-byte estimate could not fit beside retained loading state
(1,744,830,208 bytes usable). The explicit setting below admitted it at
the same resource limits. The binary printed `42`, an unchanged repeat
reported a cache hit and printed `42`, and editing only `answer.c` to return
`57` produced a cache miss and a binary that printed `57`.

```starlark
cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml", ".cargo/config.toml"],
    build_script_jobs = 1,
)
```

Both settings were tested on the same README-metadata parity binary,
`570a4d976f93e45409b636865f0fd1512c3e95a7054169c5eb319eb452503edb`.
It was built in release mode, not distributed as a release artifact.
The default run could not seed, so this is not a timing pair.

## Automatic downgrade rejected

An experiment classified a crates.io `cc` provider without the `parallel`
feature as serial, reducing the local reservation to one slot and 512 MiB.
The targeted action test failed before the change (4 slots, expected 1),
and the release `build_script` selection passed 20 tests with the change.
Adversarial review found that a crates.io source string can describe modified
vendor code, and that a second workspace build helper may lack the package
identity needed to recognize it. Even with accurate `cc` metadata, a build
script can use another native build path. The automatic downgrade was not
shipped. The explicit setting does not require new scheduler policy.

## Full Helix seed did not complete

Helix `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`, normalized by
[`helix.py`](helix.py), used `--cpu-limit 2 --memory-limit 2GiB` and a
separate 4.5 GiB sampled process-RSS guard. The release-profile allocator
trim candidate, SHA-256
`f4d9cc17df66949f63695a2ab7d8ee261ac7be9b4e72eac2099999c0eebddfec`,
hit the guard at 4,731,536 KiB sampled HWM after 216.3 s. It did not
produce `hx`.

With the explicit one-job setting and jemalloc preloaded, the README
parity binary (hash above) received SIGKILL after 143.1 s, with no guard
trigger and 3,329,164 KiB last recorded HWM. The orb kernel log at
15:00:24 UTC identifies PID 32377 as a `global_oom` victim with
`constraint=CONSTRAINT_NONE`, `task_memcg=/`, and 3,303,992 KiB anonymous
RSS. A concurrent release-build rustc process had 625,599 resident pages
(about 2.39 GiB at 4 KiB per page) in the same kernel task dump.
This was orb-wide memory exhaustion, not the Struo action budget or
the sampling guard. Neither orb run produced `hx` or yielded warm estimates.
Historical paired timings, including slower cases, are reported separately
in [the release comparison](release-helix.md).

### Larger sandbox seed

On 16 GiB Linux Tuist, the same parity binary and explicit one-job seed
used jemalloc and the same `--cpu-limit 2 --memory-limit 2GiB`. The command
reached rustc without OOM, then exited 2 after 219.52 s (3,545,436 KiB peak)
in session `01a227d6-2773-7177-8349-6dfdd0418c71`. Struo reported that
`.struo/out/libc-0.2.186/build` had changed during `cargo_helix_stdx:rustc`.

The captured directory blob `c295997a81905d8af95cd3bbe4a8d24246a710be25847d0284cdbd4d574e8134`
and the post-failure no-follow listing agree: one regular file, mode 0644,
named `.struo-build-script-status` with payload `0`. At capture it was
7.14 ms old, inside the 100 ms stat settle window; revalidation followed
over 17 seconds later. The reviewed source salts unsettled descriptions
and rejects mismatched directory descriptions before byte comparison.
This is strong evidence for a fresh-directory false positive, not proof
that no transient rewrite occurred. The check was not disabled.

A repeat using the first attempt's state progressed further but exited 2
on the same guard for `.struo/out/cargo_helix_loader/build` during
`cargo_helix_loader:rustc`. Session `01a227de-0f98-753f-880b-312aaa0b0993`,
175.40 s, 4,472,416 KiB peak. The current parity build still did not
produce `hx`.
