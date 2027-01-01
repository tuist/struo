#shellcheck shell=bash

Describe 'keyed loop prompts'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  follow_prompt() {
    cat > "$WORKSPACE/struo.star" <<'EOF'
def confirm(inputs):
    ask_person("confirm", question = "Proceed?")
loop(name = "fix-issue", key = "issue.number", inputs = {"issue": "issue.json"}, run = confirm)
EOF
    echo '{}' > "$WORKSPACE/issue.json"
    git -C "$WORKSPACE" init -q -b main || return
    git -C "$WORKSPACE" add struo.star issue.json || return
    git -C "$WORKSPACE" -c user.name=test -c user.email=test@example.com commit -qm initial || return
    prompt=$(struo --format json run fix-issue --input 'issue={"number":12,"body":"private"}' | jq -er '.reason | split("`")[3]') || return
    case "$prompt" in *private*) return 1 ;; esac
    export STRUO_BIN
    next=$(sh -c 'struo() { "$STRUO_BIN" -C "$WORKSPACE" "$@"; }; '"$prompt" | sed -n 's/^Next: //p') || return
    case "$next" in *private*) return 1 ;; esac
    sh -c 'struo() { "$STRUO_BIN" -C "$WORKSPACE" --format json "$@"; }; '"$next"
  }

  It 'prints commands that answer and resume the same run'
    When call follow_prompt
    The status should be success
    The stdout should include '"status":"passed"'
  End
End
