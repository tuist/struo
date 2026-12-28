#shellcheck shell=bash

verify_documented_script() (
  cd "$WORKSPACE" || return
  mkdir -p scripts src bin
  awk '
    /^#!\/usr\/bin\/env -S struo exec -- bash$/ { copying = 1 }
    copying && /^```/ { exit }
    copying { print }
  ' "$REPO_ROOT/web/priv/docs/guide/scripted/index.md" > scripts/build.sh
  [ -s scripts/build.sh ] || return 1
  printf '#!/bin/sh\nmkdir -p dist && cp src/index.html dist/\n' > bin/npm
  printf '#!/bin/sh\necho v24.0.0\n' > bin/node
  chmod +x scripts/build.sh bin/npm bin/node
  PATH="$WORKSPACE/bin:$(dirname "$STRUO_BIN"):$PATH"
  export PATH

  printf '{}\n' | tee package.json > package-lock.json
  printf '<h1>Welcome</h1>\n' > src/index.html
  ./scripts/build.sh > first.txt 2>&1 || return
  grep -q 'cache miss' first.txt || return
  ./scripts/build.sh > second.txt 2>&1 || return
  grep -q 'cache hit' second.txt || return

  rm -r dist
  ./scripts/build.sh > restored.txt 2>&1 || return
  grep -q 'cache hit' restored.txt || return
  [ "$(cat dist/index.html)" = '<h1>Welcome</h1>' ] || return 1

  printf '<h1>Welcome back</h1>\n' > src/index.html
  ./scripts/build.sh > changed.txt 2>&1 || return
  grep -q 'cache miss' changed.txt || return
  [ "$(cat dist/index.html)" = '<h1>Welcome back</h1>' ] || return 1

  printf '#!/bin/sh\necho v26.0.0\n' > bin/node
  ./scripts/build.sh > upgraded.txt 2>&1 || return
  grep -q 'cache miss' upgraded.txt || return
  printf 'documented script reuses, restores, and invalidates correctly\n'
)

Describe 'scripts guide'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'runs the published script through its Struo shebang'
    When call verify_documented_script
    The status should be success
    The stdout should equal 'documented script reuses, restores, and invalidates correctly'
  End
End
