# Helix leaf edit, 28 December 2026

Unpublished diagnostic. The fresh shared cache saved 23.31 seconds at 150 ms. Speedups include fetching dependencies. The 400 and 800 ms rows and their apparent crossover are provisional because those cold builds were slower. For the two runs that set the group medians, compiler activity grew by 15.41 s and fetch actions outside compilation by 1.66 s. See original-phases.csv, regenerated with `python3 phases.py results` after extraction. Concurrent intervals count once.

| Added RTT | Median seconds | Range | Median paired cold / remote |
| --- | ---: | ---: | ---: |
| 0 ms | 3.748 | 3.587–5.600 | 9.81× |
| 10 ms | 3.906 | 3.852–5.946 | 9.26× |
| 50 ms | 6.707 | 6.342–7.110 | 5.80× |
| 150 ms | 13.452 | 13.329–14.580 | 2.73× |
| 400 ms (provisional) | 31.111 | 30.255–31.977 | 1.71× |
| 800 ms (provisional) | 58.067 | 57.645–58.139 | 0.94× |

Cold Struo: 36.761 s (36.180–54.120) for rounds 1–3, 54.659 s (45.474–58.134) for the 400/800 ms follow-up, rounds 4–6. Use the round suffix to pair samples, since host speed changed. Warm first edits in rounds 1–3 took 1.445 s (1.403–2.150) for Struo and 2.409 s (2.240–2.986) for Cargo. Both used the adapter's dev profile and their own incremental defaults. Cargo is a developer reference, not an identical compiler invocation. No p95 claims.

Cargo metadata lists 14 members. The xtask binary depends on the helix-term library, not the hx binary. Changing the version string in the latter's main.rs left all library compilations reusable. All 18 edited remote runs logged remote graph reuse, 572 remote-bundle hits and 856 of 859 declared actions reused. Two helix-term build script executions and hx compilation missed. Unchanged control: 859 hits. Cold: 859 misses, including 297 fetch_response and 218 download actions despite Cargo metadata preparation. Each warm edit followed a new local build. The script checked hx --version outside the timer, including the original output on each new seed. No deeper edit or in-place revert test.

Struo's HTTP cache rejected immutable writes during resolution (see http-failure.txt). RustFS ran through the unmodified Head Start proxy: one delay per request plus one per new connection, unlimited bandwidth. Only the cache path was shaped. Each fresh case removed .struo, target, local XDG cache and state, reused the same source path, and restored a stopped server's pre-edit snapshot for remote runs. Cold runs disabled shared cache but included local writes. Timings cover CLI launch through exit, including publication. No OS page cache reset. These are loopback simulations, not production network measurements.

## Replay on Linux x86-64

From the Struo revision in meta.json with its build prerequisites, mise, curl, openssl, unzip, Python 3 and Node installed, set `run` to this directory (or its extracted copy). Use a new output directory. Ports 18093 and 18094 must be free. Only invoke measure.sh via replay.sh: it resets disposable state.

```bash
mise run graph -- --version
mise exec -- bash "$run/replay.sh" /tmp/helix-main
CASES='rtt400-4 cold-4 rtt800-4 rtt800-5 cold-5 rtt400-5 cold-6 rtt400-6 rtt800-6' mise exec -- bash "$run/replay.sh" /tmp/helix-high
CASES='cold-1 rtt25-1 rtt25-2 cold-2 cold-3 rtt25-3' mise exec -- bash "$run/replay.sh" /tmp/helix-25
tar xzf "$run/raw.tar.gz"
python3 "$run/summary.py" results
```

The original follow-up reused the same snapshot. To do that in a single replay, concatenate the default cases in replay.sh and the high-delay cases in CASES. The raw archive includes the order, CLI output, version checks, Struo sessions and proxy requests. All measured commands exited successfully. Seed, unchanged, base and smoke samples are controls. After seeding, the initial shell stopped before the control loop due to an edit while running. The corrected script resumed from the completed seed. A separate clean 25 ms replay verified the wrapper and is excluded from the matrix. The summary includes all six cold observations together; the table above separates them by round group.
