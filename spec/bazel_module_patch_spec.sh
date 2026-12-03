#shellcheck shell=bash

Describe 'Bazel single-version override patches'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  prepare_registry() {
    export STRUO_BAZEL_DRIVER="${STRUO_BAZEL_DRIVER:-$REPO_ROOT/packages/bazel/driver.py}"
    export STRUO_BAZEL_PYTHON="${STRUO_BAZEL_PYTHON:-$SPEC_PYTHON3}"
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0
    mkdir -p "$SPEC_ROOT/registry/modules/lib/1.0" "$SPEC_ROOT/registry/modules/leaf/2.0" "$SPEC_ROOT/registry/modules/leaf/3.0" "$SPEC_ROOT/registry/modules/untouched/3.0"
    printf 'module(name = "lib", version = "1.0")\n' > "$SPEC_ROOT/registry/modules/lib/1.0/MODULE.bazel"
    printf 'module(name = "leaf", version = "2.0")\n' > "$SPEC_ROOT/registry/modules/leaf/2.0/MODULE.bazel"
    printf 'module(name = "leaf", version = "3.0")\n' > "$SPEC_ROOT/registry/modules/leaf/3.0/MODULE.bazel"
    printf 'module(name = "untouched", version = "3.0")\n' > "$SPEC_ROOT/registry/modules/untouched/3.0/MODULE.bazel"
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "resolve"
kind = "bazel_module_resolution"
[target.attrs]
registries = ["file://$SPEC_ROOT/registry"]
resolver_inputs = ["MODULE.bazel", "MODULE.bazel.lock"]
TOML
    mkdir -p "$WORKSPACE/patches"
    touch "$WORKSPACE/BUILD.bazel" "$WORKSPACE/patches/BUILD.bazel"
    cat > "$WORKSPACE/MODULE.bazel" <<'BZL'
module(name = "app")
bazel_dep(name = "lib", version = "1.0")
bazel_dep(name = "untouched", version = "3.0")
single_version_override(module_name = "lib", patches = ["//patches:z.patch", "@//:a.patch"], patch_strip = 1)
BZL
    cat > "$WORKSPACE/patches/z.patch" <<'PATCH'
diff --git a/other.txt b/other.txt
--- a/other.txt
+++ b/other.txt
@@ -1 +1 @@
-old
+new
diff --git a/MODULE.bazel b/MODULE.bazel
--- a/MODULE.bazel
+++ b/MODULE.bazel
@@ -1 +1,2 @@
 module(name = "lib", version = "1.0")
+bazel_dep(name = "leaf", version = "1.0")
PATCH
    cat > "$WORKSPACE/a.patch" <<'PATCH'
diff --git a/MODULE.bazel b/MODULE.bazel
--- a/MODULE.bazel
+++ b/MODULE.bazel
@@ -1,2 +1,2 @@
 module(name = "lib", version = "1.0")
-bazel_dep(name = "leaf", version = "1.0")
+bazel_dep(name = "leaf", version = "2.0")
PATCH
  }

  resolved_modules() {
    "$STRUO_BIN" -C "$WORKSPACE" --format json build resolve --quiet > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log"; return 1; }
    local out="$WORKSPACE/.struo/out/resolve_selected"
    jq -er '.modules | keys[]' "$out/selection.json" || return
    local digest
    digest=$(shasum -a 256 "$SPEC_ROOT/registry/modules/lib/1.0/MODULE.bazel" | cut -d' ' -f1)
    jq -er --arg digest "$digest" \
      '.registry_origins["lib@1.0"].module_sha256 == $digest and (.registry_origins["untouched@3.0"] | has("patches") | not)' "$out/selection.json" || return
    test ! -e "$WORKSPACE/MODULE.bazel.lock"
  }

  It 'applies root patches in declaration order before selecting transitive modules'
    prepare_registry
    printf '%s\n' 'patches ' > "$WORKSPACE/.bazelignore"

    When call resolved_modules
    The status should be success
    The stdout should include 'leaf@2.0'
    The stdout should not include 'leaf@1.0'
    The stdout should include 'untouched@3.0'
    The stderr should be blank
  End

  patch_diagnostic() {
    "$STRUO_BIN" -C "$WORKSPACE" --format json build resolve --quiet > "$SPEC_ROOT/build.log" 2>&1 && return 1
    sed -n '/^{/p' "$SPEC_ROOT/build.log" | jq -er '.error.code'
  }

  It 'does not reinterpret a recursive pattern as a patch filename'
    prepare_registry
    cp "$WORKSPACE/a.patch" "$WORKSPACE/..."
    printf '%s\n' 'module(name = "app")' 'bazel_dep(name = "lib", version = "1.0")' 'single_version_override(module_name = "lib", patches = ["..."])' > "$WORKSPACE/MODULE.bazel"

    When call patch_diagnostic
    The status should be success
    The stdout should equal 'bazel_module_patch_label_unsupported'
  End

  It 'rejects patch packages excluded by .bazelignore'
    prepare_registry
    printf '%s\n' patches > "$WORKSPACE/.bazelignore"

    When call patch_diagnostic
    The status should be success
    The stdout should equal 'bazel_module_patch_package_missing'
  End

  It 'rejects repeated patch references that exceed the aggregate input budget'
    prepare_registry
    head -c 1048576 /dev/zero | tr '\000' a > "$WORKSPACE/a.patch"
    printf '%s\n' 'module(name = "app")' 'bazel_dep(name = "lib", version = "1.0")' 'single_version_override(module_name = "lib", patches = [":a.patch"] * 5)' > "$WORKSPACE/MODULE.bazel"

    When call patch_diagnostic
    The status should be success
    The stdout should equal 'bazel_module_patch_budget_exceeded'
  End

  It 'rejects excessive repetitions even for an empty patch'
    prepare_registry
    : > "$WORKSPACE/a.patch"
    printf '%s\n' 'module(name = "app")' 'bazel_dep(name = "lib", version = "1.0")' 'single_version_override(module_name = "lib", patches = [":a.patch"] * 257)' > "$WORKSPACE/MODULE.bazel"

    When call patch_diagnostic
    The status should be success
    The stdout should equal 'bazel_module_patch_budget_exceeded'
  End

  It 'rejects the reserved external package even with a BUILD marker'
    prepare_registry
    mv "$WORKSPACE/patches" "$WORKSPACE/external"
    printf '%s\n' 'module(name = "app")' 'bazel_dep(name = "lib", version = "1.0")' 'single_version_override(module_name = "lib", patches = ["//external:z.patch"])' > "$WORKSPACE/MODULE.bazel"

    When call patch_diagnostic
    The status should be success
    The stdout should equal 'bazel_module_patch_package_missing'
  End

  check_proposal_after_package_rule_edit() {
    resolved_modules >/dev/null || return
    local out=.struo/out/resolve_selected
    for rules in .bazelignore REPO.bazel; do
      "$STRUO_BIN" -C "$WORKSPACE" edit sources --check --file "$out/source_transaction.json" --outputs "$out" >/dev/null 2>&1 || return
      printf '%s\n' patches > "$WORKSPACE/$rules"
      if "$STRUO_BIN" -C "$WORKSPACE" edit sources --check --file "$out/source_transaction.json" --outputs "$out" > "$SPEC_ROOT/check.log" 2>&1; then return 1; fi
      grep -F "$rules" "$SPEC_ROOT/check.log" || return
      rm "$WORKSPACE/$rules"
    done
  }

  It 'guards the absence of package rules in a saved lock proposal'
    prepare_registry

    When call check_proposal_after_package_rule_edit
    The status should be success
    The stdout should include '.bazelignore'
    The stdout should include 'REPO.bazel'
  End

  prepare_build() {
    prepare_registry
    cp -R "$REPO_ROOT/fixtures/bazel_rules_rust/tools" "$WORKSPACE/tools"
    cp "$REPO_ROOT/fixtures/bazel_rules_rust/compatibility.bzl" "$WORKSPACE/compatibility.bzl"
    mkdir -p "$WORKSPACE/tools/tools/build_defs"
    cp -R "$STRUO_BAZEL_INSTALL_BASE/embedded_tools/tools/build_defs/repo" "$WORKSPACE/tools/tools/build_defs/repo"
    for module in lib/1.0 untouched/3.0; do
      local staging="$SPEC_ROOT/staging" archive="$SPEC_ROOT/registry/modules/$module/source.tar.gz"
      mkdir -p "$staging"
      printf 'fail("use the registry MODULE before applying the local patches")\n' > "$staging/MODULE.bazel"
      printf 'exports_files(["other.txt", "MODULE.bazel"])\n' > "$staging/BUILD.bazel"
      if [ "$module" = lib/1.0 ]; then printf 'archive\n'; else printf 'old\n'; fi > "$staging/other.txt"
      tar -czf "$archive" -C "$staging" MODULE.bazel BUILD.bazel other.txt || return
      local sha
      sha=$(openssl dgst -sha256 -binary "$archive" | openssl base64 -A)
      printf '{"url":"file://%s","integrity":"sha256-%s"}\n' "$archive" "$sha" > "${archive%/*}/source.json"
    done
    local lib="$SPEC_ROOT/registry/modules/lib/1.0"
    mkdir -p "$lib/patches"
    cat > "$lib/patches/registry.patch" <<'PATCH'
--- a/other.txt
+++ b/other.txt
@@ -1 +1 @@
-archive
+old
PATCH
    local patch_sha
    patch_sha=$(openssl dgst -sha256 -binary "$lib/patches/registry.patch" | openssl base64 -A)
    jq --arg integrity "sha256-$patch_sha" '. + {patch_strip: 1, patches: {"registry.patch": $integrity}}' "$lib/source.json" > "$SPEC_ROOT/source.json"
    mv "$SPEC_ROOT/source.json" "$lib/source.json"
    cat > "$WORKSPACE/BUILD.bazel" <<'BZL'
load(":compatibility.bzl", "compat_copy")
platform(name = "host")
compat_copy(name = "patched_data", src = "@lib//:other.txt")
compat_copy(name = "patched_module", src = "@lib//:MODULE.bazel")
compat_copy(name = "untouched_data", src = "@untouched//:other.txt")
BZL
    cat > "$WORKSPACE/MODULE.bazel" <<BZL
module(name = "app")
bazel_dep(name = "lib", version = "1.0")
bazel_dep(name = "untouched", version = "3.0")
single_version_override(module_name = "lib", registry = "file://$SPEC_ROOT/registry", patches = ["//patches:z.patch", "@//:a.patch"], patch_strip = 1)
single_version_override(module_name = "leaf", registry = "file://$SPEC_ROOT/registry")
single_version_override(module_name = "untouched", registry = "file://$SPEC_ROOT/registry")
local_path_override(module_name = "bazel_tools", path = "tools")
BZL
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "bazel"
kind = "bazel_workspace"
[target.attrs]
resolver_inputs = ["MODULE.bazel", "tools/MODULE.bazel"]
native_flags = ["--host_platform=//:host", "--platforms=//:host"]
TOML
  }

  built_products() {
    "$STRUO_BIN" -C "$WORKSPACE" --format json build bazel --quiet > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log"; return 1; }
    jq -e --arg expected "leaf@$1" '.modules | (keys | map(select(startswith("leaf@")))) == [$expected]' "$WORKSPACE/.struo/out/bazel_selected/selection.json" >/dev/null || return
    for product in patched_data patched_module untouched_data; do
      local file
      file=$(find "$WORKSPACE/.struo/out/bz_$product/execroot/bazel-out" -type f -name "$product.txt")
      printf '%s: %s\n' "$product" "$(cat "$file")"
    done
  }

  rebuild_after_patch_edit() {
    built_products 2.0 || return
    sed 's/+new$/+latest/' "$WORKSPACE/patches/z.patch" > "$SPEC_ROOT/z.patch"
    mv "$SPEC_ROOT/z.patch" "$WORKSPACE/patches/z.patch"
    sed 's/version = "2.0")/version = "3.0")/' "$WORKSPACE/a.patch" > "$SPEC_ROOT/a.patch"
    mv "$SPEC_ROOT/a.patch" "$WORKSPACE/a.patch"
    rm -rf "$WORKSPACE/.struo/out"
    built_products 3.0
  }

  It 'patches the repository after installing the registry module and leaves its sibling untouched'
    prepare_build

    When call rebuild_after_patch_edit
    The status should be success
    The stdout should include 'patched_data: new'
    The stdout should include 'bazel_dep(name = "leaf", version = "2.0")'
    The stdout should include 'patched_data: latest'
    The stdout should include 'bazel_dep(name = "leaf", version = "3.0")'
    The stdout should include 'untouched_data: old'
    The stderr should be blank
  End
End
