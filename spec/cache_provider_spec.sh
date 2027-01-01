#shellcheck shell=bash

Describe 'named cache providers'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'names the configured gRPC cache on lookup and upload failures'
    cat > "$WORKSPACE/struo.star" <<'STAR'
use_infrastructure(cache = {"provider": "myremote"})
infrastructure(name = "myremote", kind = "reapi", url = "grpc://127.0.0.1:1")
genrule(name = "out", outs = ["o"], cmd = "echo payload > $@")
STAR
    When call struo build out
    The status should be success
    The stdout should include 'cache miss'
    The stderr should include 'cache unavailable'
    The stderr should include 'failed to upload blobs'
    The stderr should include 'failed to upload action result'
    The stderr should include 'cache provider `myremote` failed during `connect endpoint`'
    The stderr should not include 'cache provider `tuist`'
  End
End
