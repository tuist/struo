#shellcheck shell=bash

Describe 'keyed loop prompts'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'rejects an invalid loop input before starting the run'
    cat > "$WORKSPACE/struo.star" <<'EOF'
def confirm(inputs):
    ask_person("confirm", question = "Proceed?")
loop(name = "release", inputs = {"version": "schemas/version.json"}, run = confirm)
EOF
    mkdir "$WORKSPACE/schemas"
    echo '{"type":"string"}' > "$WORKSPACE/schemas/version.json"
    git -C "$WORKSPACE" init -q -b main
    git -C "$WORKSPACE" add struo.star schemas/version.json
    git -C "$WORKSPACE" -c user.name=test -c user.email=test@example.com commit -qm initial
    When call struo --format json run release --input 'version={"a":1}'
    The status should be failure
    The stderr should include 'version'
    The stderr should include 'schema'
    The stderr should include 'string'
    The stdout should be blank
  End

  It 'accepts an unquoted number for a text input and continues the same run'
    cat > "$WORKSPACE/struo.star" <<'EOF'
def confirm(inputs):
    ask_person("confirm", question = "Release %s?" % inputs["version"])
loop(name = "release", key = "version", inputs = {"version": "version.json"}, run = confirm)
EOF
    echo '{"type":"string"}' > "$WORKSPACE/version.json"
    git -C "$WORKSPACE" init -q -b main
    git -C "$WORKSPACE" add struo.star version.json
    git -C "$WORKSPACE" -c user.name=test -c user.email=test@example.com commit -qm initial
    struo run release --input version=2.1 > /dev/null
    struo loop answer release confirm yes --input version=2.1 > /dev/null
    When call struo --format json run release --input version=2.1
    The status should be success
    The stdout should include '"status":"passed"'
  End

  run_with_schema() {
    printf 'def confirm(inputs):\n    ask_person("confirm", question = inputs["v"])\nloop(name = "release", inputs = {"v": "v.json"}, run = confirm)\n' > "$WORKSPACE/struo.star"
    echo "$1" > "$WORKSPACE/v.json"
    git -C "$WORKSPACE" init -q -b main
    git -C "$WORKSPACE" add struo.star v.json
    git -C "$WORKSPACE" -c user.name=test -c user.email=test@example.com commit -qm initial
    struo run release --input "v=$2"
  }

  It 'applies numeric limits to a number even when the schema also allows text'
    When call run_with_schema '{"type":["number","string"],"minimum":5}' 3
    The status should be failure
    The stderr should include 'does not match schema'
  End

  It 'keeps the spelling of text that looks like an exponent'
    When call run_with_schema '{"type":"string","pattern":"^[0-9a-f]{7}$"}' 12e4567
    The status should be success
    The stdout should include 'confirm`: 12e4567'
  End

  follow_prompt() {
    cat > "$WORKSPACE/struo.star" <<'EOF'
def confirm(inputs):
    ask_person("confirm", question = "Proceed?")
loop(name = "fix-issue", key = "issue.number", inputs = {"issue": "issue.json"}, run = confirm)
EOF
    echo '{"type":"object","required":["number","body"]}' > "$WORKSPACE/issue.json"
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

  It 'explains why a finished keyed run did not check the new commit'
    follow_prompt > /dev/null
    checked=$(git -C "$WORKSPACE" rev-parse --short=12 HEAD)
    git -C "$WORKSPACE" -c user.name=test -c user.email=test@example.com commit -qm newer --allow-empty
    head=$(git -C "$WORKSPACE" rev-parse --short=12 HEAD)
    When call struo run fix-issue --input 'issue={"number":12}'
    The status should be success
    The stdout should include "This run checked $checked, and HEAD is now $head."
    The stdout should include 'Showing the previous result.'
    The stdout should include 'use another value for `issue.number` in the input files and run `struo run fix-issue --input issue=@new-issue.json`'
  End
End
