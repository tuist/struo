#shellcheck shell=bash

Describe 'Parallel Apple resources'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find ibtool >/dev/null 2>&1 ||
      ! xcrun --find xcstringstool >/dev/null 2>&1 || ! xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1
  }

  build_app() {
    (close_shellspec_fds; STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0 struo --format json build App) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || {
      cat "$SPEC_ROOT/build.err" >&2
      return 1
    }
  }

  catalog_digest() {
    struo --format json query evidence Kit000:build > "$SPEC_ROOT/catalog-evidence.json" || return
    jq -er --arg path ".struo/out/Kit000/Kit000.framework/fr.lproj/$1.strings" '
      last(.[] | select(.kind == "action_result" and (.outputs | has($path)))).action_digest
    ' "$SPEC_ROOT/catalog-evidence.json"
  }

  check_product() {
    app="$WORKSPACE/.struo/out/App/App.app"
    test -s "$app/Assets.car" && test -s "$app/Screen000.storyboardc/Info.plist" &&
      test -s "$app/Screen001.nib" &&
      test "$(plutil -extract CFBundleIcons.CFBundlePrimaryIcon.CFBundleIconName raw "$app/Info.plist")" = AppIcon &&
      test "$(plutil -extract fixture raw "$app/Frameworks/Kit000.framework/fr.lproj/Table000.strings")" = "$1" &&
      test "$(plutil -extract fixture raw "$app/Frameworks/Kit000.framework/fr.lproj/Table001.strings")" = fr-1 &&
      test -f "$app/Frameworks/Kit001.framework/Kit001" && test -f "$app/Frameworks/Kit002.framework/Kit002" &&
      codesign --verify --deep --strict "$app"
  }

  rebuild_after_catalog_edit() {
    "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/parallel_apple_resources/make_project.py" "$WORKSPACE" || return
    build_app && check_product fr-0 || return
    edited=$(catalog_digest Table000) || return
    unchanged=$(catalog_digest Table001) || return

    "$SPEC_PYTHON3" - "$WORKSPACE/Strings/Table000.xcstrings" <<'PY' || return
import json
from pathlib import Path
import sys

path = Path(sys.argv[1])
catalog = json.loads(path.read_text())
catalog["strings"]["fixture"]["localizations"]["fr"]["stringUnit"]["value"] = "fr-edited"
path.write_text(json.dumps(catalog))
PY
    build_app && check_product fr-edited || return
    test "$(catalog_digest Table000)" != "$edited" || return
    test "$(catalog_digest Table001)" = "$unchanged" || {
      echo 'Editing one catalog changed another catalog’s action key' >&2
      jq -c '.[] | select(.kind == "action_result" and (.outputs | has(".struo/out/Kit000/Kit000.framework/fr.lproj/Table001.strings"))) | {id, action_digest, input_digest, cache, created_at_unix_ms, outputs: (.outputs | keys), input_fingerprint}' "$SPEC_ROOT/catalog-evidence.json" >&2
      return 1
    }
  }

  It 'rebuilds the edited catalog without invalidating its sibling and seals the app'
    Skip if 'requires an iOS Simulator SDK and Xcode resource tools' xcode_unavailable
    When call rebuild_after_catalog_edit
    The status should be success
  End
End
