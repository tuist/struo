#shellcheck shell=bash

Describe 'Dockerfile native project'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  discover_image_without_manifest() {
    cp "$REPO_ROOT/crates/struo-frontend/prelude/examples/dockerfile-image-instructions/Dockerfile" "$WORKSPACE/Dockerfile"
    cp "$REPO_ROOT/crates/struo-frontend/prelude/examples/dockerfile-image-instructions/message.txt" "$WORKSPACE/message.txt"
    test ! -e "$WORKSPACE/struo.star" || return
    local report
    report=$(struo --format json query targets) || return
    jq -e 'any(.[]; .kind == "dockerfile_image" and .id == "image")' <<< "$report" || return
    report=$(struo --format json query target image) || return
    jq -e '.kind == "dockerfile_image"' <<< "$report" || return
    report=$(struo --format json lint --fail-on error image) || return
    jq -e '.status == "completed"' <<< "$report" || return
  }

  It 'discovers and lints an image with no struo.star'
    When call discover_image_without_manifest
    The status should be success
    The stdout should include 'true'
  End

  lint_compose_build_context() {
    git -C "$WORKSPACE" init -q || return
    declare_projects 'apps/*'
    mkdir -p "$WORKSPACE/apps/web" "$WORKSPACE/deploy" "$WORKSPACE/vendor" "$WORKSPACE/empty"
    printf 'shared\n' > "$WORKSPACE/shared.txt"
    printf 'vendor source\n' > "$WORKSPACE/vendor/source.txt"
    printf 'not-for-the-repro\n' > "$WORKSPACE/vendor/Dockerfile.bak"
    printf 'ignored\n' > "$WORKSPACE/ignored.txt"
    printf 'ignored.txt\n' > "$WORKSPACE/ignore.rules"
    ln -s ignore.rules "$WORKSPACE/.dockerignore" || return
    mkdir -p "$WORKSPACE/ops"
    mkdir -p "$WORKSPACE/unused"
    printf 'not-for-the-repro\n' > "$WORKSPACE/unused/.dockerignore"
    printf 'not-for-the-repro\n' > "$WORKSPACE/private.env"
    ln -s ../private.env "$WORKSPACE/ops/.dockerignore" || return
    mkfifo "$WORKSPACE/ops/compose.yaml" || return
    printf 'FROM scratch\nCOPY shared.txt /shared.txt\nCOPY ignored.txt /ignored.txt\nCOPY empty/ /empty/\n' > "$WORKSPACE/apps/web/Dockerfile"
    cat > "$WORKSPACE/deploy/compose.yaml" <<'EOF_COMPOSE'
services:
  web:
    environment:
      PASSWORD: not-for-the-repro
    build:
      context: ..
      dockerfile: apps/web/Dockerfile
EOF_COMPOSE
    local findings='[.findings[] | select(.rule_id == "missing_copy_source") | .location.line]'
    local report
    report=$(struo --format json lint --fail-on error apps/web/image) || return
    jq -c "$findings" <<< "$report" || return
    ln -s ../../ignore.rules "$WORKSPACE/apps/web/Dockerfile.dockerignore" || return
    ln -sfn private.env "$WORKSPACE/.dockerignore" || return
    struo --format json query graph-repro --output "$SPEC_ROOT/repro" >/dev/null || return
    local replay="$SPEC_ROOT/repro/workspace"
    test -f "$replay/deploy/compose.yaml" && ! grep -Rq 'not-for-the-repro' "$SPEC_ROOT/repro" || return
    test ! -e "$replay/ops/.dockerignore" && test ! -e "$replay/ops/compose.yaml" || return
    test ! -e "$replay/.dockerignore" || return
    cmp "$WORKSPACE/ignore.rules" "$replay/apps/web/Dockerfile.dockerignore" || return
    test -f "$replay/shared.txt" && test ! -s "$replay/shared.txt" || return
    test -f "$replay/vendor/source.txt" && test ! -s "$replay/vendor/source.txt" || return
    test -f "$replay/vendor/Dockerfile.bak" && test ! -s "$replay/vendor/Dockerfile.bak" || return
    test -d "$replay/empty" || return
    report=$("$STRUO_BIN" -C "$replay" --format json lint --fail-on error apps/web/image) || return
    jq -c "$findings" <<< "$report" || return
    ln -sfn ../../missing.rules "$WORKSPACE/apps/web/Dockerfile.dockerignore" || return
    ln -sfn ignore.rules "$WORKSPACE/.dockerignore" || return
    struo --format json query graph-repro --output "$SPEC_ROOT/dangling" >/dev/null || return
    cmp "$WORKSPACE/ignore.rules" "$SPEC_ROOT/dangling/workspace/.dockerignore" || return
    report=$("$STRUO_BIN" -C "$SPEC_ROOT/dangling/workspace" --format json lint --fail-on error apps/web/image) || return
    jq -c "$findings" <<< "$report"
  }

  It 'uses the Compose context and its ignore file for a discovered Dockerfile'
    When call lint_compose_build_context
    The status should be success
    The line 1 of stdout should equal '[3]'
    The line 2 of stdout should equal '[3]'
    The line 3 of stdout should equal '[3]'
  End

  lint_unsupported_context_hint() {
    git -C "$WORKSPACE" init -q || return
    declare_projects 'apps/*'
    mkdir -p "$WORKSPACE/apps/web" "$WORKSPACE/deploy" || return
    printf 'FROM scratch\n' > "$WORKSPACE/apps/web/Dockerfile"
    printf 'services:\n  web:\n    build:\n      context: ..\n      dockerfile: apps/web/Dockerfile\n' > "$WORKSPACE/deploy/compose.yaml"
    case "$1" in
      oversized-compose)
        dd if=/dev/zero of="$WORKSPACE/compose.yaml" bs=1 count=1 seek=16777216 2>/dev/null || return
        ;;
      inline-bake)
        cat > "$WORKSPACE/docker-bake.hcl" <<'EOF_BAKE'
target "web" {
  context = "."
  dockerfile = "apps/web/Dockerfile"
}
target "inline" {
  context = "apps/web"
  dockerfile = "Dockerfile"
  dockerfile-inline = "FROM scratch"
}
EOF_BAKE
        ;;
    esac
    struo --format json lint apps/web/image
  }

  Describe 'unsupported context hints'
    Parameters
      oversized-compose 'compose.yaml contains unreadable or unsupported Compose data'
      inline-bake 'docker-bake.hcl contains inherited, matrix, or inline build declarations'
    End

    It 'rejects unsupported hints even beside a valid literal declaration'
      When call lint_unsupported_context_hint "$1"
      The status should be failure
      The stdout should be blank
      The stderr should include 'dockerfile_context_unsupported'
      The stderr should include "$2"
      The stderr should include 'Declare a dockerfile_image target with explicit dockerfile and context paths'
    End
  End

  export_external_effective_ignore() {
    git -C "$WORKSPACE" init -q || return
    declare_projects 'apps/*'
    mkdir -p "$WORKSPACE/apps/web"
    printf 'FROM scratch\n' > "$WORKSPACE/apps/web/Dockerfile"
    printf 'shared.txt\n' > "$SPEC_ROOT/external.rules"
    if [ "$1" = external ]; then
      ln -s "$SPEC_ROOT/external.rules" "$WORKSPACE/apps/web/Dockerfile.dockerignore" || return
    else
      printf '\377\n' > "$WORKSPACE/apps/web/Dockerfile.dockerignore"
    fi
    struo --format json query graph-repro --output "$SPEC_ROOT/repro"
  }

  It 'rejects graph repro when an effective ignore file points outside the workspace'
    When call export_external_effective_ignore external
    The status should be failure
    The stderr should include 'it points outside the workspace'
  End

  It 'rejects graph repro when an effective ignore file is not UTF-8'
    When call export_external_effective_ignore invalid
    The status should be failure
    The stderr should include 'cannot be read as bounded UTF-8 text'
  End

  lint_linked_context_parent() {
    git -C "$WORKSPACE" init -q || return
    declare_projects 'apps/*'
    mkdir -p "$WORKSPACE/apps/web" "$WORKSPACE/apps/worker" "$WORKSPACE/real/sub"
    printf 'FROM scratch\n' > "$WORKSPACE/Dockerfile"
    printf 'ignored.txt\n' > "$WORKSPACE/real/rules"
    ln -s real/rules "$WORKSPACE/Dockerfile.dockerignore" || return
    ln -s missing.rules "$WORKSPACE/.dockerignore" || return
    printf 'reserved\n' > "$WORKSPACE/.struo-redacted-link-0"
    printf 'shared\n' > "$WORKSPACE/real/sub/shared.txt"
    printf 'FROM scratch\nCOPY shared.txt /shared.txt\n' > "$WORKSPACE/apps/web/Dockerfile"
    cp "$WORKSPACE/apps/web/Dockerfile" "$WORKSPACE/apps/worker/Dockerfile" || return
    printf '{"target":{"web":{"context":"Dockerfile.dockerignore/sub","dockerfile":"../../apps/web/Dockerfile"},"worker":{"context":".dockerignore/sub","dockerfile":"../../apps/worker/Dockerfile"}}}\n' > "$WORKSPACE/docker-bake.json"
    if struo --format json lint apps/web/image > "$SPEC_ROOT/original.log" 2>&1; then return 1; fi
    grep -q 'dockerfile_context_is_symlink' "$SPEC_ROOT/original.log" || return
    struo --format json query graph-repro --output "$SPEC_ROOT/repro" >/dev/null || return
    local replay="$SPEC_ROOT/repro/workspace"
    test "$(readlink "$replay/.dockerignore")" = '.struo-redacted-link-1' || return
    test ! -e "$replay/.dockerignore" || return
    test "$(readlink "$replay/Dockerfile.dockerignore")" = '.struo-redacted-link-2' || return
    cmp "$WORKSPACE/real/rules" "$replay/Dockerfile.dockerignore" || return
    if "$STRUO_BIN" -C "$replay" --format json lint apps/web/image > "$SPEC_ROOT/replay.log" 2>&1; then return 1; fi
    grep -q 'dockerfile_context_is_symlink' "$SPEC_ROOT/replay.log" || return
    grep -q 'traverses symbolic link Dockerfile.dockerignore' "$SPEC_ROOT/replay.log"
  }

  It 'rejects a build context with a symlinked ancestor in the original and replay'
    When call lint_linked_context_parent
    The status should be success
  End

  prepare_image_build_probe() {
    printf 'FROM scratch\n' > "$WORKSPACE/Dockerfile"
    mkdir -p "$SPEC_ROOT/bin"
    cat > "$SPEC_ROOT/bin/docker" <<'EOF_DOCKER'
#!/bin/sh
if [ "$1" = buildx ] && [ "$2" = version ]; then
    echo 'test Docker Buildx probe reached' >&2
fi
exit 1
EOF_DOCKER
    chmod +x "$SPEC_ROOT/bin/docker"
    export PATH="$SPEC_ROOT/bin:$PATH"
  }

  It 'selects the discovered image for a targetless build'
    prepare_image_build_probe
    When call struo build
    The status should be failure
    The stderr should include 'test Docker Buildx probe reached'
  End

  It 'selects the discovered image when resolver fallback is ambiguous'
    prepare_image_build_probe
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("empty.star", "empty_workspace")

modules(paths = ["empty.star"])

empty_workspace(name = "first")

empty_workspace(name = "second")
STAR
    cat > "$WORKSPACE/empty.star" <<'STAR'
def _resolve(ctx):
    return {"targets": [], "roots": []}

empty_workspace = target_kind(resolver = _resolve, verbs = [verb("build", [])])
STAR
    When call struo build
    The status should be failure
    The stderr should include 'test Docker Buildx probe reached'
  End

  lint_discovered_image() {
    local report
    report=$(struo --format json lint --fail-on error) || return
    jq -e '.status == "completed" and any(.findings[]; .rule_id == "missing_copy_source" and .location.path == "Dockerfile")' <<< "$report"
  }

  It 'selects the discovered image for a targetless lint'
    printf 'FROM scratch\nCOPY missing.txt /missing.txt\n' > "$WORKSPACE/Dockerfile"

    When call lint_discovered_image
    The status should be success
    The stdout should equal 'true'
  End

  discover_lowercase_dockerfiles() {
    declare_projects docker both named
    mkdir -p "$WORKSPACE/docker" "$WORKSPACE/both" "$WORKSPACE/named"
    printf 'FROM scratch\n' > "$WORKSPACE/docker/dockerfile"
    printf 'FROM scratch\n' > "$WORKSPACE/docker/builder-go.dockerfile"
    printf 'FROM scratch\n' > "$WORKSPACE/docker/dockerfile.dev"
    printf 'irrelevant\n' > "$WORKSPACE/docker/dockerfile.dev.dockerignore"
    printf 'FROM scratch\n' > "$WORKSPACE/both/Dockerfile"
    if [ ! -e "$WORKSPACE/both/dockerfile" ]; then
      printf 'FROM alpine\n' > "$WORKSPACE/both/dockerfile"
    fi
    printf 'FROM alpine\n' > "$WORKSPACE/named/dev.Dockerfile"
    printf 'FROM scratch\n' > "$WORKSPACE/named/dockerfile.dev"
    printf 'FROM scratch\n' > "$WORKSPACE/named/dockerfile.Dockerfile"
    local targets replay recipe
    targets=$(struo --format json query targets) || return
    jq -c '[.[] | select(.kind == "dockerfile_image") | .id] | sort' <<< "$targets" || return
    struo --format json query graph-repro --output "$SPEC_ROOT/repro" >/dev/null || return
    for recipe in docker/dockerfile docker/builder-go.dockerfile docker/dockerfile.dev docker/dockerfile.dev.dockerignore; do
      cmp "$WORKSPACE/$recipe" "$SPEC_ROOT/repro/workspace/$recipe" || return
    done
    replay=$("$STRUO_BIN" -C "$SPEC_ROOT/repro/workspace" --format json query targets) || return
    test "$replay" = "$targets" || return
    for pair in 'both/image Dockerfile' 'docker/builder-go_image builder-go.dockerfile' 'docker/dev_image dockerfile.dev' 'docker/image dockerfile' 'named/dev_image dev.Dockerfile' 'named/dockerfile_image dockerfile.Dockerfile'; do
      target=${pair% *}
      recipe=${pair#* }
      result=$(struo --format json query target "$target") || return
      jq -e --arg recipe "$recipe" '.srcs == [$recipe]' <<< "$result" >/dev/null || return
    done
  }

  It 'discovers lowercase recipes and prefers Dockerfile when both default names exist'
    When call discover_lowercase_dockerfiles
    The status should be success
    The stdout should equal '["both/image","docker/builder-go_image","docker/dev_image","docker/image","named/dev_image","named/dockerfile_image"]'
  End

  lint_disposable_context() {
    mkdir -p "$WORKSPACE/.struo-scratch-abandoned"
    printf 'not a context input\n' > "$WORKSPACE/.struo-scratch-abandoned/output"
    printf 'FROM scratch\nCOPY .struo-scratch-abandoned/output /output\n' > "$WORKSPACE/Dockerfile"
    local report
    report=$(struo --format json lint --fail-on error image) || return
    jq -c '[.findings[].rule_id]' <<< "$report"
  }

  It 'keeps disposable runtime output out of the discovered build context'
    When call lint_disposable_context
    The status should be success
    The stdout should include '"missing_copy_source"'
  End

  lint_explicit_disposable_context() {
    mkdir -p "$WORKSPACE/.struo-scratch-abandoned/nested"
    printf 'not a context input\n' > "$WORKSPACE/.struo-scratch-abandoned/nested/output"
    printf 'FROM scratch\nCOPY output /output\n' > "$WORKSPACE/Dockerfile"
    cat > "$WORKSPACE/struo.star" <<'EOF'
dockerfile_image(name = "image", context = ".struo-scratch-abandoned/nested")
EOF
    local report
    report=$(struo --format json lint --fail-on error image) || return
    jq -c '[.findings[].rule_id]' <<< "$report"
  }

  It 'excludes disposable runtime output from explicitly rooted walks'
    When call lint_explicit_disposable_context
    The status should be success
    The stdout should include '"missing_copy_source"'
  End

  discover_named_dockerfiles() {
    mkdir -p "$WORKSPACE/apps/web" "$WORKSPACE/apps/api"
    printf 'web\n' > "$WORKSPACE/apps/web/index.txt"
    printf 'api\n' > "$WORKSPACE/apps/api/index.txt"
    printf 'FROM alpine:3.20\nCOPY apps/web /app\n' > "$WORKSPACE/Dockerfile.web"
    printf 'apps/api\n' > "$WORKSPACE/Dockerfile.web.dockerignore"
    printf 'FROM alpine:3.20\nCOPY apps/api /app\nCOPY apps/web /web\n' > "$WORKSPACE/api.Dockerfile"
    printf 'apps/web\n' > "$WORKSPACE/api.Dockerfile.dockerignore"
    printf 'FROM alpine:3.20\nCOPY apps /apps\n' > "$WORKSPACE/Dockerfile"
    printf '*.tmp\n' > "$WORKSPACE/Dockerfile.dockerignore"
    local report
    report=$(struo --format json query targets) || return
    jq -c '[.[] | .id] | sort' <<< "$report" || return
    for target in image web_image api_image; do
      report=$(struo --format json lint --fail-on error "$target") || return
      jq -c --arg target "$target" '[$target, .status, ([.findings[].location.path] | unique), [.findings[] | select(.rule_id == "missing_copy_source") | .location.line]]' <<< "$report" || return
    done
  }

  lint_changing_package_sources() {
    cat > "$WORKSPACE/Dockerfile" <<'EOF_RECIPE'
FROM alpine:3.25.1@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e
RUN apt-get --update install --yes curl
RUN go install github.com/go-delve/delve/cmd/dlv@latest
RUN go install github.com/go-delve/delve/cmd/dlv@v1.25.0
RUN apt update && apt install --yes curl
RUN apt-get install --yes rsync && rsync --update -a /a /b
RUN apt-get -qq update
RUN ["npm", "install", "-g", "pnpm@latest"]
EOF_RECIPE
    struo --format json lint image |
      jq -c '[.findings[] | select(.rule_id == "mutable_package_repository") | .location.line]'
  }

  It 'reports package sources that can change under the newer apt syntax and @latest installs'
    When call lint_changing_package_sources
    The status should be success
    The stdout should equal '[2,3,5,7,8]'
  End

  It 'discovers one image per Dockerfile.<name> and <name>.Dockerfile, with its own .dockerignore'
    When call discover_named_dockerfiles
    The status should be success
    The line 1 of stdout should equal '["api_image","image","web_image"]'
    The line 2 of stdout should equal '["image","completed",["Dockerfile"],[]]'
    The line 3 of stdout should equal '["web_image","completed",["Dockerfile.web"],[]]'
    The line 4 of stdout should equal '["api_image","completed",["api.Dockerfile"],[3]]'
  End

  discover_rendered_recipes_only() {
    git -C "$WORKSPACE" init -q || return
    mkdir -p "$WORKSPACE/7.4/alpine"
    printf '{{ if env.variant == "alpine" then ( -}}\nFROM alpine:{{ .alpine.version }}\n' > "$WORKSPACE/Dockerfile.template"
    printf '{{ .base }}\n' > "$WORKSPACE/Dockerfile.alpine.tmpl"
    printf '{{ .base }}\n' > "$WORKSPACE/dockerfile.debian.tmpl"
    printf 'FROM scratch\nCOPY payload /payload\n' > "$WORKSPACE/7.4/alpine/Dockerfile"
    printf 'FROM scratch\n' > "$WORKSPACE/Dockerfile.template.debug"
    printf 'data\n' > "$WORKSPACE/payload"
    declare_projects 7.4/alpine
    printf '{"target":{"alpine":{"context":".","dockerfile":"7.4/alpine/Dockerfile"}}}\n' > "$WORKSPACE/docker-bake.json"
    local targets replay recipe report directory
    targets=$(struo --format json query targets) || return
    jq -c 'map(.id) | sort' <<< "$targets" || return
    struo --format json query graph-repro --output "$SPEC_ROOT/repro" >/dev/null || return
    replay="$SPEC_ROOT/repro/workspace"
    for recipe in Dockerfile.template Dockerfile.alpine.tmpl dockerfile.debian.tmpl; do
      test -f "$replay/$recipe" && test ! -s "$replay/$recipe" || return
    done
    for recipe in 7.4/alpine/Dockerfile Dockerfile.template.debug; do
      cmp "$WORKSPACE/$recipe" "$replay/$recipe" || return
    done
    targets=$("$STRUO_BIN" -C "$replay" --format json query targets) || return
    jq -c 'map(.id) | sort' <<< "$targets" || return
    for directory in "$WORKSPACE" "$replay"; do
      report=$("$STRUO_BIN" -C "$directory" --format json lint 7.4/alpine/image) || return
      jq -e '.status == "completed" and all(.findings[]; .rule_id != "missing_copy_source")' <<< "$report" || return
    done
    printf 'FROM scratch\nCOPY missing /missing\n' > "$WORKSPACE/Dockerfile.template"
    cat > "$WORKSPACE/struo.star" <<'EOF_STAR'
dockerfile_image(
    name = "explicit_template_name",
    dockerfile = "Dockerfile.template",
)
EOF_STAR
    report=$(struo --format json lint --fail-on error explicit_template_name) || return
    jq -e 'any(.findings[]; .rule_id == "missing_copy_source" and .location.path == "Dockerfile.template")' <<< "$report"
  }

  It 'discovers rendered recipes but not template inputs in the workspace or graph replay'
    When call discover_rendered_recipes_only
    The status should be success
    The line 1 of stdout should equal '["7.4/alpine/image","template.debug_image"]'
    The line 2 of stdout should equal '["7.4/alpine/image","template.debug_image"]'
    The line 3 of stdout should equal 'true'
    The line 4 of stdout should equal 'true'
    The line 5 of stdout should equal 'true'
  End

  lint_context_with_negation() {
    mkdir -p "$WORKSPACE/dist/linux/amd64" "$WORKSPACE/site" "$WORKSPACE/site "
    printf 'binary\n' > "$WORKSPACE/dist/linux/amd64/traefik"
    printf 'site\n' > "$WORKSPACE/site/index.html"
    printf 'site with a trailing space\n' > "$WORKSPACE/site /index.html"
    printf 'dist/\n!dist/**/traefik\nsite/\nsite /\nC:/not-context\n' > "$WORKSPACE/.dockerignore"
    printf '# syntax=docker/dockerfile:1\nFROM scratch\nCOPY ./dist/linux/amd64/traefik /\nCOPY site/index.html /\nCOPY ["site /index.html", "/index.html"]\n' > "$WORKSPACE/Dockerfile"
    local report
    report=$(struo --format json lint --fail-on error image) || return
    jq -c '[.findings[] | select(.rule_id == "missing_copy_source") | .location.line]' <<< "$report" || return
    for exception in '!**/index.html' './!site/index.html' '!site /' '!^site/**/index.html'; do
      printf 'dist/\n!dist/**/traefik\nsite/\n%s\n' "$exception" > "$WORKSPACE/.dockerignore"
      report=$(struo --format json lint --fail-on error image) || return
      jq -c '[.findings[] | select(.rule_id == "missing_copy_source") | .location.line]' <<< "$report" || return
    done
  }

  It 'keeps a generated binary re-included without staging unrelated ignored directories'
    When call lint_context_with_negation
    The status should be success
    The line 1 of stdout should equal '[4]'
    The line 2 of stdout should equal '[]'
    The line 3 of stdout should equal '[]'
    The line 4 of stdout should equal '[]'
    The line 5 of stdout should equal '[]'
  End
End

Describe 'Dockerfile default builder'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  docker_unavailable() {
    ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1
  }

  build_with_bake_context() {
    git -C "$WORKSPACE" init -q || return
    declare_projects 'apps/*'
    local package="apps/web-${SPEC_ROOT##*.}"
    mkdir -p "$WORKSPACE/$package"
    printf 'repo root\n' > "$WORKSPACE/shared.txt"
    printf 'FROM scratch\nCOPY shared.txt /shared.txt\n' > "$WORKSPACE/$package/Dockerfile"
    if [ "$1" = buildkit ]; then
      printf 'ONBUILD ENV SAMPLE=yes\n' >> "$WORKSPACE/$package/Dockerfile"
    fi
    printf 'archive sentinel\n' > "$WORKSPACE/image.tar"
    cat > "$WORKSPACE/docker-bake.json" <<EOF_BAKE
{"target":{"web":{"context":"$package","dockerfile":"Dockerfile"}}}
EOF_BAKE
    cat > "$WORKSPACE/docker-bake.hcl" <<EOF_BAKE
target "web" {
  context = "."
  dockerfile = "$package/Dockerfile"
  output = ["type=tar,dest=image.tar"]
}
EOF_BAKE
    cat > "$WORKSPACE/docker-bake.override.json" <<'EOF_BAKE'
{"target":{"web":{"context":"."}}}
EOF_BAKE
    export DOCKER_CONFIG="${DOCKER_CONFIG:-$SPEC_ORIGINAL_HOME/.docker}"
    struo --format json build "$package/image" > "$SPEC_ROOT/result.json" || return
    jq -e '.status == "completed"' "$SPEC_ROOT/result.json" >/dev/null || return
    test "$(cat "$WORKSPACE/image.tar")" = 'archive sentinel' || return
    local archive="$WORKSPACE/.struo/out/$package/image/image.docker.tar" layer
    layer=$(tar -xOf "$archive" manifest.json | jq -er '.[0].Layers[-1]') || return
    tar -xOf "$archive" "$layer" > "$SPEC_ROOT/layer.tar" || return
    tar -xOf "$SPEC_ROOT/layer.tar" shared.txt
  }

  It 'builds a discovered Dockerfile with its Bake context'
    Skip if 'Docker is unavailable' docker_unavailable
    When call build_with_bake_context instructions
    The status should be success
    The stdout should equal 'repo root'
  End

  It 'uses the Bake context in whole-file execution as well'
    Skip if 'Docker is unavailable' docker_unavailable
    When call build_with_bake_context buildkit
    The status should be success
    The stdout should equal 'repo root'
  End

  build_empty_bake_context() {
    git -C "$WORKSPACE" init -q || return
    declare_projects 'apps/*'
    local package="apps/empty-${SPEC_ROOT##*.}"
    mkdir -p "$WORKSPACE/$package" "$WORKSPACE/--quiet"
    printf 'FROM scratch\nCOPY . /context/\n' > "$WORKSPACE/$package/Dockerfile"
    if [ "$1" = buildkit ]; then
      printf 'ONBUILD ENV SAMPLE=yes\n' >> "$WORKSPACE/$package/Dockerfile"
    fi
    printf 'not the context\n' > "$WORKSPACE/$package/package-only.txt"
    printf '{"target":{"web":{"context":"./--quiet","dockerfile":"../%s/Dockerfile"}}}\n' "$package" > "$WORKSPACE/docker-bake.json"
    export DOCKER_CONFIG="${DOCKER_CONFIG:-$SPEC_ORIGINAL_HOME/.docker}"
    struo --format json build "$package/image" > "$SPEC_ROOT/result.json" || return
    local archive="$WORKSPACE/.struo/out/$package/image/image.docker.tar" layer
    layer=$(tar -xOf "$archive" manifest.json | jq -er '.[0].Layers[-1]') || return
    tar -xOf "$archive" "$layer" > "$SPEC_ROOT/layer.tar" || return
    tar -tf "$SPEC_ROOT/layer.tar" > "$SPEC_ROOT/layer.txt" || return
    if grep -q 'package-only.txt' "$SPEC_ROOT/layer.txt"; then return 1; fi
    jq -e '.status == "completed"' "$SPEC_ROOT/result.json"
  }

  It 'stages an empty sibling Bake context for whole-file execution'
    Skip if 'Docker is unavailable' docker_unavailable
    When call build_empty_bake_context buildkit
    The status should be success
    The stdout should equal 'true'
  End

  It 'stages an empty sibling Bake context for instruction execution'
    Skip if 'Docker is unavailable' docker_unavailable
    When call build_empty_bake_context instructions
    The status should be success
    The stdout should equal 'true'
  End

  build_with_linked_ignore() {
    git -C "$WORKSPACE" init -q || return
    declare_projects 'apps/*'
    local package="apps/ignore-${SPEC_ROOT##*.}"
    mkdir -p "$WORKSPACE/$package" "$WORKSPACE/assets"
    printf 'FROM scratch\nCOPY . /context/\nONBUILD ENV SAMPLE=yes\n' > "$WORKSPACE/$package/Dockerfile"
    printf 'assets/private.txt\n' > "$WORKSPACE/ignore.rules"
    ln -s ../../ignore.rules "$WORKSPACE/$package/Dockerfile.dockerignore" || return
    printf 'hidden\n' > "$WORKSPACE/assets/private.txt"
    printf 'visible\n' > "$WORKSPACE/assets/public.dat"
    printf '{"target":{"web":{"context":".","dockerfile":"%s/Dockerfile"}}}\n' "$package" > "$WORKSPACE/docker-bake.json"
    export DOCKER_CONFIG="${DOCKER_CONFIG:-$SPEC_ORIGINAL_HOME/.docker}"
    struo --format json build "$package/image" > "$SPEC_ROOT/result.json" || return
    local archive="$WORKSPACE/.struo/out/$package/image/image.docker.tar" layer
    layer=$(tar -xOf "$archive" manifest.json | jq -er '.[0].Layers[-1]') || return
    tar -xOf "$archive" "$layer" > "$SPEC_ROOT/layer.tar" || return
    tar -tf "$SPEC_ROOT/layer.tar"
  }

  It 'applies linked recipe ignore rules in whole-file execution'
    Skip if 'Docker is unavailable' docker_unavailable
    When call build_with_linked_ignore
    The status should be success
    The stdout should include 'context/assets/public.dat'
    The stdout should not include 'private.txt'
    The stdout should not include '.struo/'
  End

  build_native_image_with_default_builder() {
    printf 'FROM scratch\nCOPY message.txt /message.txt\n' > "$WORKSPACE/Dockerfile"
    printf 'default builder\n' > "$WORKSPACE/message.txt"
    export DOCKER_CONFIG="${DOCKER_CONFIG:-$SPEC_ORIGINAL_HOME/.docker}"
    unset BUILDX_BUILDER
    test ! -e "$WORKSPACE/struo.star" || return
    local report
    report=$(struo --format json build image) || return
    jq -e '.status == "completed"' <<< "$report" || return
    test -s "$WORKSPACE/.struo/out/image/image.docker.tar"
  }

  It 'builds a discovered image without configuring a builder'
    Skip if 'Docker is unavailable' docker_unavailable
    When call build_native_image_with_default_builder
    The status should be success
    The stdout should include 'true'
  End
End

Describe 'Dockerfile image layer caches'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  docker_builder_unconfigured() {
    [ -z "${STRUO_DOCKER_TEST_BUILDER:-}" ]
  }

  build_image_expect_cache() {
    result="$(struo --format json build image)" || return
    printf '%s\n' "$result"
    [ "$(printf '%s' "$result" | jq -r '.cache')" = "$1" ]
  }

  build_and_restore_images() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/dockerfile-image-layer-cache/." "$WORKSPACE/"
    export DOCKER_CONFIG="${DOCKER_CONFIG:-$SPEC_ORIGINAL_HOME/.docker}"
    cat > "$WORKSPACE/struo.star" <<EOF_MANIFEST
dockerfile_image(
    name = "base_image",
    srcs = ["Dockerfile", "message.txt"],
    execution_mode = "buildkit",
    builder = "$STRUO_DOCKER_TEST_BUILDER",
    cacheable = True,
    platform = "linux/arm64",
    export_cache = True,
    pull = False,
    network = "none",
)

dockerfile_image(
    name = "image",
    srcs = ["context.Dockerfile", "message.txt"],
    dependencies = {"caches": ["base_image"]},
    execution_mode = "buildkit",
    dockerfile = "context.Dockerfile",
    builder = "$STRUO_DOCKER_TEST_BUILDER",
    cacheable = True,
    platform = "linux/arm64",
    pull = False,
    network = "none",
)
EOF_MANIFEST
    build_image_expect_cache miss || return
    test -s "$WORKSPACE/.struo/out/base_image/layer-cache/index.json" || return
    test -s "$WORKSPACE/.struo/out/image/image.docker.tar" || return
    cp "$WORKSPACE/.struo/out/image/image.docker.tar" "$SPEC_ROOT/original.docker.tar" || return
    rm -rf "$WORKSPACE/.struo/out"
    build_image_expect_cache hit || return
    cmp "$SPEC_ROOT/original.docker.tar" "$WORKSPACE/.struo/out/image/image.docker.tar" || return
    printf '# changed consumer\n' >> "$WORKSPACE/context.Dockerfile"
    build_image_expect_cache miss || return
    test -s "$WORKSPACE/.struo/out/base_image/layer-cache/index.json" || return
    test -s "$WORKSPACE/.struo/out/image/image.docker.tar" || return
    latest_log="$(ls -t "$(struo_log_dir)"/*.log | head -1)"
    jq -s -e 'any(.[]; .fields.identifier == "base_image:dockerfile-build" and .fields.cache == "hit")' "$latest_log" >/dev/null || return
    printf 'changed source\n' > "$WORKSPACE/message.txt"
    build_image_expect_cache miss || return
    layers="$(tar -xOf "$WORKSPACE/.struo/out/image/image.docker.tar" manifest.json | jq -r '.[0].Layers[]')" || return
    for layer in $layers; do
      tar -xOf "$WORKSPACE/.struo/out/image/image.docker.tar" "$layer" > "$SPEC_ROOT/layer.tar" || return
      members="$(tar -tf "$SPEC_ROOT/layer.tar")" || return
      if printf '%s\n' "$members" | grep -E '(^|/)\.struo(/|$)'; then
        return 1
      fi
    done
  }

  It 'imports declared layers and restores the archive and cache after output deletion'
    Skip if 'set STRUO_DOCKER_TEST_BUILDER to a container or remote builder' docker_builder_unconfigured
    When call build_and_restore_images
    The status should be success
    The stdout should include '"cache":"miss"'
    The stdout should include '"cache":"hit"'
  End
End

Describe 'Dockerfile instruction actions'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  instruction_builder_unconfigured() {
    [ -z "${STRUO_DOCKER_TEST_BUILDER:-}" ]
  }

  build_instruction_image() {
    result="$(struo --format json build image)" || return
    printf '%s\n' "$result"
    [ "$(printf '%s' "$result" | jq -r '.cache')" = "$1" ]
  }

  restore_and_invalidate_instructions() {
    export PATH="/usr/bin:$PATH"
    export DOCKER_CONFIG="${DOCKER_CONFIG:-$SPEC_ORIGINAL_HOME/.docker}"
    cat > "$WORKSPACE/Dockerfile" <<'EOF_RECIPE'
FROM alpine:3.25.1@sha256:b5ac4df5e99669dffdfe70f57cf3002dc86c84de66424814811c8c035428ed4a AS base
WORKDIR /app
COPY early.txt /app/early.txt
RUN cat early.txt > built.txt
FROM base AS fork
COPY late.txt /app/late.txt
RUN test "$(stat -c %Y built.txt)" -gt 0 && cat built.txt late.txt > result.txt
FROM scratch
COPY --from=fork /app/result.txt /result.txt
CMD ["/result.txt"]
EOF_RECIPE
    printf 'early\n' > "$WORKSPACE/early.txt"
    printf 'late\n' > "$WORKSPACE/late.txt"
    cat > "$WORKSPACE/struo.star" <<EOF_MANIFEST
dockerfile_image(
    name = "image",
    srcs = ["Dockerfile", "early.txt", "late.txt"],
    builder = "$STRUO_DOCKER_TEST_BUILDER",
    platform = "linux/arm64",
    cacheable = True,
    pull = False,
    network = "none",
)
EOF_MANIFEST
    build_instruction_image miss || return
    test -s "$WORKSPACE/.struo/out/image/instructions/4/image/index.json" || return
    cp "$WORKSPACE/.struo/out/image/image.docker.tar" "$SPEC_ROOT/original.docker.tar" || return
    rm -rf "$WORKSPACE/.struo/out"
    build_instruction_image hit || return
    cmp "$SPEC_ROOT/original.docker.tar" "$WORKSPACE/.struo/out/image/image.docker.tar" || return
    printf 'changed late source\n' > "$WORKSPACE/late.txt"
    build_instruction_image miss || return
    test -s "$WORKSPACE/.struo/out/image/instructions/5/image/index.json" || return
    latest_log="$(ls -t "$(struo_log_dir)"/*.log | head -1)"
    jq -s -e 'any(.[]; .fields.identifier == "image:4:run" and .fields.cache == "hit")' "$latest_log" >/dev/null || return
    jq -s -e 'any(.[]; .fields.identifier == "image:6:copy" and .fields.cache == "miss")' "$latest_log" >/dev/null || return
    layer="$(tar -xOf "$WORKSPACE/.struo/out/image/image.docker.tar" manifest.json | jq -r '.[0].Layers[-1]')" || return
    tar -xOf "$WORKSPACE/.struo/out/image/image.docker.tar" "$layer" > "$SPEC_ROOT/layer.tar" || return
    content="$(tar -xOf "$SPEC_ROOT/layer.tar" result.txt)" || return
    [ "$content" = "$(printf 'early\nchanged late source')" ] || return
    struo --format json lint image || return
  }

  It 'restores instruction snapshots and reuses the prefix when a later source changes'
    Skip if 'set STRUO_DOCKER_TEST_BUILDER to a container or remote builder' instruction_builder_unconfigured
    When call restore_and_invalidate_instructions
    The status should be success
    The stdout should include '"cache":"hit"'
    The stdout should include '"status":"completed"'
  End

  dockerignore_edit_keeps_context_free_steps() {
    export PATH="/usr/bin:$PATH"
    export DOCKER_CONFIG="${DOCKER_CONFIG:-$SPEC_ORIGINAL_HOME/.docker}"
    cat > "$WORKSPACE/Dockerfile" <<'EOF_RECIPE'
FROM alpine:3.25.1@sha256:b5ac4df5e99669dffdfe70f57cf3002dc86c84de66424814811c8c035428ed4a
RUN echo built > /built.txt
COPY early.txt /early.txt
EOF_RECIPE
    printf 'early\n' > "$WORKSPACE/early.txt"
    printf 'README.md\n' > "$WORKSPACE/.dockerignore"
    cat > "$WORKSPACE/struo.star" <<EOF_MANIFEST
dockerfile_image(
    name = "cached_image",
    builder = "$STRUO_DOCKER_TEST_BUILDER",
    platform = "linux/arm64",
    cacheable = True,
    pull = False,
    network = "none",
)
EOF_MANIFEST
    struo --format json build cached_image >/dev/null || return
    printf 'docs/\n' >> "$WORKSPACE/.dockerignore"
    struo --format json build cached_image >/dev/null || return
    latest_log="$(ls -t "$(struo_log_dir)"/*.log | head -1)"
    jq -s -c '[.[] | select((.fields.identifier // "") | test("^cached_image:[0-9]+:")) | [.fields.identifier, .fields.cache]] | sort' "$latest_log"
  }

  It 'keeps instructions that read no context files cached when .dockerignore changes'
    Skip if 'set STRUO_DOCKER_TEST_BUILDER to a container or remote builder' instruction_builder_unconfigured
    When call dockerignore_edit_keeps_context_free_steps
    The status should be success
    The stdout should include '["cached_image:1:from","hit"]'
    The stdout should include '["cached_image:2:run","hit"]'
    The stdout should include '["cached_image:3:copy","miss"]'
  End
End
