# Prepares the Helix checkout used by every route. The resulting local commit is the
# 55c6ff4f that `hx --version` prints; it adds only these two appends to the pin.
set -eu
git init -q prepared && cd prepared
git remote add origin https://github.com/helix-editor/helix
git fetch -q --depth 1 origin 1a3fdfda6dfdda4567af6093a6249bb2bb422fc6 && git checkout -q FETCH_HEAD
printf '\n[env]\nHELIX_DISABLE_AUTO_GRAMMAR_BUILD = "1"\n' >>.cargo/config.toml
printf '\n[profile.dev]\ndebug = 0\n' >>Cargo.toml
git -c user.email=a@b -c user.name=b commit -qam setup
cargo fetch --locked --quiet
