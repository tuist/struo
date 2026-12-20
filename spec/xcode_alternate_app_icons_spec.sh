#shellcheck shell=bash

Describe 'Xcode alternate app icons'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  actool_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --find actool >/dev/null 2>&1
  }

  app_icons() {
    cp -R "$REPO_ROOT/fixtures/xcode_alternate_app_icons/." "$WORKSPACE/" || return 1
    if [ "$1" = all ]; then
      sed -i '' 's/ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES = (AmberIcon);/ASSETCATALOG_COMPILER_INCLUDE_ALL_APPICON_ASSETS = YES;/' "$WORKSPACE/App.xcodeproj/project.pbxproj" || return 1
    fi
    # actool starts an ibtoold daemon that outlives the build; closing
    # ShellSpec's descriptors keeps it from holding the spec open.
    (
      close_shellspec_fds
      cd "$WORKSPACE" && STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0 struo build App --format json
    ) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" < /dev/null || { tail -20 "$SPEC_ROOT/build.err"; return 1; }
    app="$WORKSPACE/.struo/out/App/App.app"
    xcrun assetutil --info "$app/Assets.car" > "$SPEC_ROOT/assets.json" || return 1
    "$SPEC_PYTHON3" - "$app/Info.plist" "$SPEC_ROOT/assets.json" <<'PY'
import json
import plistlib
import sys

with open(sys.argv[1], 'rb') as f:
    info = plistlib.load(f)
with open(sys.argv[2]) as f:
    names = {asset.get('Name') for asset in json.load(f)}
print('Assets.car:', ', '.join(name for name in ('AppIcon', 'AmberIcon', 'TealIcon') if name in names))
for key in ('CFBundleIcons', 'CFBundleIcons~ipad'):
    alternate = info.get(key, {}).get('CFBundleAlternateIcons', {})
    print(key + ':', ', '.join(sorted(alternate)) or '(absent)')
PY
  }

  It 'compiles the selected alternate icon'
    Skip if 'requires Xcode' actool_unavailable
    When call app_icons selected
    The status should be success
    The line 1 of output should equal 'Assets.car: AppIcon, AmberIcon'
    The line 2 of output should equal 'CFBundleIcons: AmberIcon'
    The line 3 of output should equal 'CFBundleIcons~ipad: AmberIcon'
  End

  It 'compiles every icon set when all are included'
    Skip if 'requires Xcode' actool_unavailable
    When call app_icons all
    The status should be success
    The line 1 of output should equal 'Assets.car: AppIcon, AmberIcon, TealIcon'
    The line 2 of output should equal 'CFBundleIcons: AmberIcon, TealIcon'
    The line 3 of output should equal 'CFBundleIcons~ipad: AmberIcon, TealIcon'
  End
End
