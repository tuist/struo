#shellcheck shell=bash

Describe 'Struo-owned Go graph loading'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  go_owned_toolchain_unavailable() {
    ! command -v go >/dev/null 2>&1
  }

  go_owned_recorded_bootstrap_unavailable() {
    case "$(uname -s)" in Linux|Darwin) return 1 ;; esac
    return 0
  }

  install_go_graph_guard() {
    real_go="$(command -v go)"
    mkdir -p "$SPEC_ROOT/bin"
    cat > "$SPEC_ROOT/bin/go" <<SH
#!/bin/sh
printf '%s\n' "\$*" >> "$SPEC_ROOT/go-calls"
case "\$1:\$2" in
  list:*|mod:graph|mod:edit|work:edit) echo 'native graph loader forbidden' >&2; exit 97 ;;
esac
exec "$real_go" "\$@"
SH
    chmod +x "$SPEC_ROOT/bin/go"
    PATH="$SPEC_ROOT/bin:$PATH"
    export PATH
  }

  owned_go_graph_without_native_loader() {
    install_go_graph_guard
    mkdir -p "$WORKSPACE/vendor/example.test/value" "$WORKSPACE/vendor/example.test/check" "$WORKSPACE/vendor/example.test/leaf" "$WORKSPACE/cmd/tool" "$WORKSPACE/assets" "$SPEC_ROOT/bin"
    printf 'module example.test/owned\n\ngo 1.24\nrequire (\n example.test/value v1.0.0\n example.test/check v1.0.0\n example.test/leaf v1.0.0\n)\n' > "$WORKSPACE/go.mod"
    printf '# example.test/value v1.0.0\n## explicit; go 1.24\nexample.test/value\n# example.test/check v1.0.0\n## explicit; go 1.24\nexample.test/check\n# example.test/leaf v1.0.0\n## explicit; go 1.24\nexample.test/leaf\n' > "$WORKSPACE/vendor/modules.txt"
    printf 'package value\nconst Number = 7\n' > "$WORKSPACE/vendor/example.test/value/value.go"
    printf 'package check\nimport "example.test/leaf"\nconst Number = leaf.Number\n' > "$WORKSPACE/vendor/example.test/check/check.go"
    printf 'package leaf\nconst Number = 7\n' > "$WORKSPACE/vendor/example.test/leaf/leaf.go"
    printf 'package owned\nimport (_ "embed"; "example.test/value")\n//go:embed assets/message.txt\nvar Message string\nconst Number = value.Number\n' > "$WORKSPACE/main.go"
    printf 'package main\nimport "example.test/owned"\nfunc main() { println(owned.Number) }\n' > "$WORKSPACE/cmd/tool/main.go"
    printf 'package owned_test\nimport ("testing"; "example.test/owned"; "example.test/check")\nfunc TestNumber(t *testing.T) { if owned.Number != check.Number { t.Fatal(owned.Number) } }\n' > "$WORKSPACE/main_test.go"
    printf 'payload\n' > "$WORKSPACE/assets/message.txt"
    struo --quiet build --sandbox copied-inputs --all > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log"; return 1; }
    test -f "$WORKSPACE/.struo/out/go_cmd_tool/go_cmd_tool" || return
    test ! -d "$WORKSPACE/.struo/out/go_owned_test" || return
    if grep -E '^test .*\-c( |$)' "$SPEC_ROOT/go-calls"; then return 1; fi
    PATH="${PATH#"$SPEC_ROOT/bin:"}"
    GOENV=off
    GOTOOLCHAIN=local
    CGO_ENABLED=0
    export PATH GOENV GOTOOLCHAIN CGO_ENABLED
    struo --quiet build --all > "$SPEC_ROOT/canonical-build.log" 2>&1 || { cat "$SPEC_ROOT/canonical-build.log"; return 1; }
    test ! -d "$WORKSPACE/.struo/out/go_owned_test" || return
    struo --format json query targets > "$SPEC_ROOT/targets.json" || return
    jq -e 'any(.[]; .kind == "go_test" and .name == "go_owned_test") and any(.[]; .kind == "go_package_dependencies" and (.deps | index("go_module_example.test_check-v1.0.0")) and (.deps | index("go_module_example.test_leaf-v1.0.0"))) and any(.[]; .kind == "go_package_dependencies" and .deps == ["go_module_example.test_value-v1.0.0"])' "$SPEC_ROOT/targets.json" >/dev/null || return
    jq -se 'all(.[]; .fields.message != "spawning local command" or all(.spans[]?; .target != "go_owned_test"))' "$(struo_log_dir)"/*.log >/dev/null || return
    struo --format json test --sandbox copied-inputs go_owned_test > "$SPEC_ROOT/test.json" 2> "$SPEC_ROOT/test.log" || { cat "$SPEC_ROOT/test.log"; return 1; }
    results="$(jq -er '.test_results' "$SPEC_ROOT/test.json")" || return
    jq -e 'any(.cases[]; .name == "TestNumber" and .status == "passed")' "$WORKSPACE/$results" >/dev/null || return
    struo --format json query targets > "$SPEC_ROOT/after-test.json" || return
    cmp "$SPEC_ROOT/targets.json" "$SPEC_ROOT/after-test.json" || return
    mv "$WORKSPACE/assets/message.txt" "$WORKSPACE/assets/actual.txt"
    ln -s actual.txt "$WORKSPACE/assets/message.txt"
    if struo --quiet build --sandbox copied-inputs --all > "$SPEC_ROOT/symlink.log" 2>&1; then return 1; fi
    grep -q 'go_embed_unsupported' "$SPEC_ROOT/symlink.log" || { cat "$SPEC_ROOT/symlink.log"; return 1; }
    rm "$WORKSPACE/assets/message.txt"
    mv "$WORKSPACE/assets/actual.txt" "$WORKSPACE/assets/message.txt"
    printf '# example.test/value v1.0.0\nexample.test/value\n' > "$WORKSPACE/vendor/modules.txt"
    if struo --quiet build --sandbox copied-inputs --all > "$SPEC_ROOT/vendor.log" 2>&1; then return 1; fi
    grep -q 'Go requirement is not marked explicit in vendor/modules.txt' "$SPEC_ROOT/vendor.log" || { cat "$SPEC_ROOT/vendor.log"; return 1; }
    if grep -E '^(list |mod graph|mod edit|work edit)' "$SPEC_ROOT/go-calls"; then return 1; fi
    printf 'owned package graph built and tested without native graph commands\n'
  }

  It 'loads and executes vendor, command, embed and external-test targets without native graph commands'
    Skip if 'Go toolchain unavailable on this host' go_owned_toolchain_unavailable
    When call owned_go_graph_without_native_loader
    The status should be success
    The stdout should equal 'owned package graph built and tested without native graph commands'
  End

  owned_go_recorded_configuration_replay() {
    export GOTOOLCHAIN=local GOWORK=off CGO_ENABLED=0
    unset GODEBUG
    printf 'module example.test/replay\n\ngo 1.24\n' > "$WORKSPACE/go.mod"
    printf 'package replay\nconst Value = 17\n' > "$WORKSPACE/value.go"
    printf 'package replay\nimport "testing"\nfunc TestValue(t *testing.T) { if Value != 17 { t.Fatal(Value) } }\n' > "$WORKSPACE/value_test.go"
    case "$(uname -s)" in
      Darwin) default_config="$HOME/Library/Application Support/go/env" ;;
      Linux) default_config="$XDG_CONFIG_HOME/go/env" ;;
      *) return 1 ;;
    esac
    mkdir -p "$(dirname "$default_config")"
    ln -s "$WORKSPACE" "$SPEC_ROOT/workspace-alias"
    for mode in default override disabled; do
      case "$mode" in
        default) unset GOENV; config="$default_config" ;;
        override) export GOENV="$SPEC_ROOT/override.env"; config="$GOENV" ;;
        disabled) export GOENV=off; config="$default_config" ;;
      esac
      rm -f "$config"
      struo --quiet build --all > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log"; return 1; }
      struo --format json query targets > "$SPEC_ROOT/before.json" || return
      "$STRUO_BIN" -C "$SPEC_ROOT/workspace-alias" --format json query targets > "$SPEC_ROOT/alias.json" || return
      cmp "$SPEC_ROOT/before.json" "$SPEC_ROOT/alias.json" || return
      struo --quiet test go_replay_test > "$SPEC_ROOT/test.log" 2>&1 || { cat "$SPEC_ROOT/test.log"; return 1; }
      struo --format json query targets > "$SPEC_ROOT/after.json" || return
      cmp "$SPEC_ROOT/before.json" "$SPEC_ROOT/after.json" || return
      printf 'CGO_ENABLED=1\n' > "$config"
      if [ "$mode" = disabled ]; then
        struo --format json query targets > "$SPEC_ROOT/ignored.json" || return
        cmp "$SPEC_ROOT/after.json" "$SPEC_ROOT/ignored.json" || return
      else
        if struo --format json query targets > "$SPEC_ROOT/stale.json" 2> "$SPEC_ROOT/stale.err"; then return 1; fi
        grep -q deferred_graph_incomplete "$SPEC_ROOT/stale.err" || return
        struo --quiet build --all > "$SPEC_ROOT/rebuild.log" 2>&1 || { cat "$SPEC_ROOT/rebuild.log"; return 1; }
        struo --format json query targets > "$SPEC_ROOT/refreshed.json" || return
        printf 'CGO_ENABLED=0\n' > "$config"
        if struo --format json query targets > "$SPEC_ROOT/stale.json" 2> "$SPEC_ROOT/stale.err"; then return 1; fi
        grep -q deferred_graph_incomplete "$SPEC_ROOT/stale.err" || return
        struo --quiet build --all > "$SPEC_ROOT/rebuild.log" 2>&1 || { cat "$SPEC_ROOT/rebuild.log"; return 1; }
      fi
      struo --format json query targets > "$SPEC_ROOT/settled.json" || return
      CC=struo-nonexistent-compiler struo --format json query targets > "$SPEC_ROOT/cc.json" || return
      cmp "$SPEC_ROOT/settled.json" "$SPEC_ROOT/cc.json" || return
      if GOROOT="$SPEC_ROOT/missing-toolchain" struo --format json query targets > "$SPEC_ROOT/root.json" 2> "$SPEC_ROOT/root.err"; then return 1; fi
      grep -q GOROOT "$SPEC_ROOT/root.err" || { cat "$SPEC_ROOT/root.err"; return 1; }
      struo --format json query targets > "$SPEC_ROOT/restored.json" || return
    done
    printf 'configuration replay observes defaults, overrides, disabled files, environment and canonical cwd\n'
  }

  It 'invalidates recorded Go bootstrap only when its configuration inputs change'
    Skip if 'Go toolchain unavailable on this host' go_owned_toolchain_unavailable
    Skip if 'Recorded Go bootstrap requires Linux or macOS' go_owned_recorded_bootstrap_unavailable
    When call owned_go_recorded_configuration_replay
    The status should be success
    The stdout should equal 'configuration replay observes defaults, overrides, disabled files, environment and canonical cwd'
  End

  owned_go_rejects_incompatible_sandbox() {
    printf 'module example.test/policy\n\ngo 1.24\n' > "$WORKSPACE/go.mod"
    printf 'package policy\nconst Value = 1\n' > "$WORKSPACE/main.go"
    if struo --quiet build --sandbox read-only-workspace --all > "$SPEC_ROOT/policy.log" 2>&1; then return 1; fi
    grep -q 'read-only-workspace requires an uncached command or deterministic stdout capture without setup' "$SPEC_ROOT/policy.log" || { cat "$SPEC_ROOT/policy.log"; return 1; }
    printf 'incompatible sandbox diagnosed\n'
  }

  It 'diagnoses the read-only-workspace policy conflict before probing'
    Skip if 'Go toolchain unavailable on this host' go_owned_toolchain_unavailable
    When call owned_go_rejects_incompatible_sandbox
    The status should be success
    The stdout should equal 'incompatible sandbox diagnosed'
  End

  owned_go_workspace_without_native_loader() {
    install_go_graph_guard
    mkdir -p "$WORKSPACE/lib" "$WORKSPACE/tool"
    declare_projects lib tool
    printf 'go 1.27\nuse (\n ./lib\n ./tool\n)\n' > "$WORKSPACE/go.work"
    printf 'module example.test/work/lib\n\ngo 1.24\n' > "$WORKSPACE/lib/go.mod"
    printf 'package lib\nconst Number = 19\n' > "$WORKSPACE/lib/lib.go"
    printf 'module example.test/work/tool\n\ngo 1.24\nrequire example.test/work/lib v1.0.0\n' > "$WORKSPACE/tool/go.mod"
    printf 'package main\nimport "example.test/work/lib"\nfunc main() { println(lib.Number) }\n' > "$WORKSPACE/tool/main.go"
    struo --quiet build --sandbox copied-inputs --all > "$SPEC_ROOT/workspace.log" 2>&1 || { cat "$SPEC_ROOT/workspace.log"; return 1; }
    binary="$WORKSPACE/.struo/out/tool/go_tool/go_tool"
    test -x "$binary" || { cat "$SPEC_ROOT/workspace.log"; return 1; }
    value="$("$binary" 2>&1)"
    test "$value" = 19 || return 1
    if grep -E '^(list |mod graph|mod edit|work edit)' "$SPEC_ROOT/go-calls"; then return 1; fi
    printf 'native workspace modules built without native graph commands\n'
  }

  It 'discovers native go.work members and preserves their cross-module dependency'
    Skip if 'Go toolchain unavailable on this host' go_owned_toolchain_unavailable
    When call owned_go_workspace_without_native_loader
    The status should be success
    The stdout should equal 'native workspace modules built without native graph commands'
  End

  owned_go_proxy_controls() {
    "$SPEC_PYTHON3" - "$STRUO_BIN" "$SPEC_ROOT" <<'EOF_PY'
import base64
import hashlib
import json
import os
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import subprocess
import sys
import threading

binary, root = sys.argv[1], Path(sys.argv[2])
manifest = b"module example.test/unused\n\ngo 1.24\n"
record = hashlib.sha256(manifest).hexdigest() + "  go.mod\n"
checksum = base64.b64encode(hashlib.sha256(record.encode()).digest()).decode()
requests = []

class Proxy(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        requests.append(self.path)
        route = self.path.split("/")[2]
        if route in {"missing", "gone", "broken"}:
            self.send_error({"missing": 404, "gone": 410, "broken": 500}[route])
            return
        if route == "redirect":
            self.send_response(302)
            self.send_header("Location", self.path.replace("/redirect/", "/ok/", 1))
            self.end_headers()
            return
        if self.path.endswith(".info"):
            body = json.dumps({"Version": "v1.0.0", "Time": "2026-01-01T00:00:00Z"}).encode()
        elif self.path.endswith(".mod"):
            body = manifest if route != "badsum" else manifest + b"// different\n"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.end_headers()
        self.wfile.write(body)

server = ThreadingHTTPServer(("127.0.0.1", 0), Proxy)
thread = threading.Thread(target=server.serve_forever, daemon=True)
thread.start()
origin = "http://127.0.0.1:" + str(server.server_port)
try:
    for name, routes, success, fallback, private in [
        ("missing", "missing,ok", True, True, False),
        ("gone", "gone,ok", True, True, False),
        ("comma", "broken,ok", False, False, False),
        ("pipe", "broken|ok", True, True, False),
        ("follow", "redirect", True, True, False),
        ("checksum", "badsum|ok", False, False, False),
        ("private", "ok", False, False, True),
    ]:
        project = root / name
        project.mkdir()
        (project / "go.mod").write_text("module example.test/app\n\ngo 1.24\nrequire example.test/unused v1.0.0\n")
        (project / "go.sum").write_text("example.test/unused v1.0.0/go.mod h1:" + checksum + "\n")
        (project / "app.go").write_text("package app\n")
        proxy_origin = origin + "/" + name
        proxy = routes.replace("|", "|" + proxy_origin + "/").replace(",", "," + proxy_origin + "/")
        env = {**os.environ, "GOENV": "off", "GOWORK": "off", "GOTOOLCHAIN": "local",
               "CGO_ENABLED": "0", "GOFLAGS": "-mod=readonly", "GOSUMDB": "off",
               "GONOPROXY": "example.test" if private else "none", "GOPROXY": proxy_origin + "/" + proxy,
               "GOMODCACHE": str(root / (name + "-modcache"))}
        requests.clear()
        result = subprocess.run([binary, "-C", str(project), "--format", "json", "build", "go"],
                                env=env, capture_output=True, text=True)
        assert (result.returncode == 0) == success, (name, result.stdout, result.stderr)
        assert any("/ok/" in path for path in requests) == fallback, (name, requests)
        assert not any(path.endswith(".zip") for path in requests), requests
        if private:
            assert not requests, requests
            assert "go_metadata_transport_unsupported" in result.stderr, result.stderr
        if name == "checksum":
            assert "checksum mismatch" in result.stderr, result.stderr
        assert (project / "go.sum").read_text() == "example.test/unused v1.0.0/go.mod h1:" + checksum + "\n"
    print("proxy fallback, redirects, privacy and checksum boundaries preserved")
finally:
    server.shutdown()
    thread.join()
    server.server_close()
EOF_PY
  }

  It 'preserves proxy fallback, redirects and trust boundaries for metadata-only dependencies'
    Skip if 'Go toolchain unavailable on this host' go_owned_toolchain_unavailable
    When call owned_go_proxy_controls
    The status should be success
    The stdout should equal 'proxy fallback, redirects, privacy and checksum boundaries preserved'
  End
End
