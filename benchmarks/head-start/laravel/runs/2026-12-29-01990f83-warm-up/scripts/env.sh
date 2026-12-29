# source me: isolated client for the warm-up lab
L=$HOME_REAL/.cache/warmup/lab
export RUSTUP_HOME=$HOME_REAL/.rustup RUSTUP_TOOLCHAIN=1.100.1
export HOME=$L/client CARGO_HOME=$L/client/.cargo XDG_STATE_HOME=$L/client/state XDG_CACHE_HOME=/workspace/amp/lab-cache XDG_RUNTIME_DIR=$L/client/runtime TMPDIR=$L/client/tmp XDG_CONFIG_HOME=$L/empty
export PATH=$HOME_REAL/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin:$PATH
unset CI RUSTFLAGS CARGO_TARGET_DIR CARGO_INCREMENTAL TUIST_TOKEN
mkdir -m700 -p $L/client/runtime $L/client/tmp $L/empty
