# shellcheck shell=bash
# Shared shellspec helpers.

REPO_ROOT="$(cd "$SHELLSPEC_PROJECT_ROOT" && pwd)"
STRUO_BIN="${STRUO_BIN:-${REPO_ROOT}/target/release/struo}"
# Resolve before HOME isolation makes mise shims lose their configuration.
SPEC_PYTHON3="${SPEC_PYTHON3:-$(python3 -c 'import sys; print(sys.executable)')}"
export REPO_ROOT STRUO_BIN SPEC_PYTHON3

spec_helper_precheck() {
  if [ ! -x "$STRUO_BIN" ]; then
    abort "struo binary missing at $STRUO_BIN - run 'cargo build --release' first"
  fi
}

spec_helper_loaded() { :; }

setup_workspace() {
  SPEC_ROOT="$(mktemp -d -t struo-spec.XXXXXX)"
  WORKSPACE="$SPEC_ROOT/workspace"
  # Per-test XDG roots and HOME so struo's CAS, runtime sockets, session
  # logs, and materialized data land under the test's tempdir instead of
  # the user's real home. They sit beside the workspace, not inside it: a
  # fixture whose package root is the workspace globs `./**/*`, and the
  # session logs each concurrent test batch writes under HOME would
  # otherwise change that glob's matches mid-run and invalidate the
  # analysis another batch is relying on.
  XDG_CACHE_HOME="$SPEC_ROOT/xdg/cache"
  XDG_STATE_HOME="$SPEC_ROOT/xdg/state"
  XDG_DATA_HOME="$SPEC_ROOT/xdg/data"
  XDG_CONFIG_HOME="$SPEC_ROOT/xdg/config"
  XDG_RUNTIME_DIR="$SPEC_ROOT/xdg/runtime"
  SPEC_ORIGINAL_HOME="${HOME:-}"
  SPEC_ORIGINAL_MSB_PATH="${MSB_PATH:-}"
  HOME="$SPEC_ROOT/home"
  mkdir -p "$WORKSPACE" "$XDG_CACHE_HOME" "$XDG_STATE_HOME" "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$XDG_RUNTIME_DIR" "$HOME"
  export SPEC_ROOT WORKSPACE XDG_CACHE_HOME XDG_STATE_HOME XDG_DATA_HOME XDG_CONFIG_HOME XDG_RUNTIME_DIR HOME SPEC_ORIGINAL_HOME
  if [ "${STRUO_RUN_MICROSANDBOX_SPECS:-}" = "1" ]; then
    MSB_HOME="$(mktemp -d /tmp/struo-msb.XXXXXX)"
    if [ -z "${MSB_PATH:-}" ] && [ -x "$SPEC_ORIGINAL_HOME/.microsandbox/bin/msb" ]; then
      MSB_PATH="$SPEC_ORIGINAL_HOME/.microsandbox/bin/msb"
    fi
    export MSB_HOME MSB_PATH
  fi
}

# Adds ARGUMENTS to the call in struo.star that declares the target NAME.
add_arguments() {
  NAME="$1" ARGUMENTS="$2" perl -pi -e \
    's/\bname = "\Q$ENV{NAME}\E"/name = "$ENV{NAME}", $ENV{ARGUMENTS}/' "$WORKSPACE/struo.star"
}

# Names the directories, relative to the workspace, whose native projects Struo
# reads besides the root.
declare_projects() {
  touch "$WORKSPACE/struo.star"
  PROJECTS="$*" perl -0777 -pi -e '
    my $projects = join ", ", map { "\"$_\"" } ".", split " ", $ENV{PROJECTS};
    /\A((?:load\(.*\n)*)/;
    substr($_, length $1, 0) = "workspace(projects = [$projects])\n";
  ' "$WORKSPACE/struo.star"
}

# Declares what stdin declares in directory PATH of struo.star, replacing what
# an earlier call declared there.
declare_directory() {
  DIRECTORY="$1" perl -0777 -e '
    my ($path, $file) = ($ENV{DIRECTORY}, $ARGV[0]);
    (my $name = $path) =~ s/\W/_/g;
    my $body = <STDIN>;
    my $loads = join "", $body =~ /^load\(.*\n/mg;
    $body =~ s/^load\(.*\n//mg;
    $body =~ s/^\n+|\n+\z//g;
    $body =~ s/^(?=.)/    /mg;
    my $root = "";
    if (open my $in, "<", $file) { $root = <$in>; }
    $root =~ s/\n?def $name\(\):\n.*?\ndirectory\("\Q$path\E", $name\)\n//s;
    open my $out, ">", $file or die;
    for my $load (split /^/, $loads) { $root = $load . $root if index($root, $load) < 0; }
    print $out $root, "\ndef $name():\n$body\n\ndirectory(\"$path\", $name)\n";
  ' "$WORKSPACE/struo.star"
}

# Moves the targets that struo.star declares at its top level to directory PATH.
declare_in() {
  mv "$WORKSPACE/struo.star" "$SPEC_ROOT/moved.star" || return
  declare_directory "$1" < "$SPEC_ROOT/moved.star"
}

cleanup_workspace() {
  case "${MSB_HOME:-}" in
    /tmp/struo-msb.*)
      rm -rf -- "$MSB_HOME"
      ;;
  esac
  unset MSB_HOME
  if [ -n "${SPEC_ORIGINAL_MSB_PATH:-}" ]; then
    MSB_PATH="$SPEC_ORIGINAL_MSB_PATH"
    export MSB_PATH
  else
    unset MSB_PATH
  fi
  if [ -n "${SPEC_ROOT:-}" ] && [ -d "$SPEC_ROOT" ]; then
    rm -rf "$SPEC_ROOT"
  fi
  unset SPEC_ROOT WORKSPACE
  if [ -n "${SPEC_ORIGINAL_HOME:-}" ]; then
    HOME="$SPEC_ORIGINAL_HOME"
    export HOME
  else
    unset HOME
  fi
  unset XDG_CACHE_HOME XDG_STATE_HOME XDG_DATA_HOME XDG_CONFIG_HOME XDG_RUNTIME_DIR SPEC_ORIGINAL_HOME SPEC_ORIGINAL_MSB_PATH
}

python3() {
  "$SPEC_PYTHON3" "$@"
}

close_shellspec_fds() {
  for fixture_fd in /dev/fd/*; do
    fixture_fd="${fixture_fd##*/}"
    case "$fixture_fd" in
      0|1|2|*[!0-9]*) continue ;;
    esac
    eval "exec ${fixture_fd}>&-"
  done
}

start_python_server() {
  # A fixture must not keep ShellSpec's private pipes open after its test ends.
  close_shellspec_fds
  exec "$SPEC_PYTHON3" "$REPO_ROOT/fixtures/server_launcher.py" "$@" </dev/null
}

wait_for_server_file() {
  readiness_file="$1"
  server_pid="$2"
  attempts=0
  while [ ! -s "$readiness_file" ]; do
    if ! kill -0 "$server_pid" 2>/dev/null; then
      printf 'test server exited before creating %s\n' "$readiness_file" >&2
      return 1
    fi
    if [ "$attempts" -ge 200 ]; then
      printf 'test server did not become ready within 10 seconds: %s\n' "$readiness_file" >&2
      return 1
    fi
    attempts=$((attempts + 1))
    sleep 0.05
  done
}

struo() {
  "$STRUO_BIN" -C "$WORKSPACE" "$@"
}

# Target-name prefix under which a native Swift package seed lowers its
# package targets. Pass the seed's target id; a discovered root package's seed
# is `swift_package`.
swift_package_catalog() {
  local seed="${1:-swift_package}" hash
  if [ "$(uname -s)" = Darwin ]; then
    hash=$(printf '%s' "$seed" | shasum -a 256) || return
  else
    hash=$(printf '%s' "$seed" | sha256sum) || return
  fi
  printf '%sSwiftPackageGraph_%.16s' "${seed%"${seed##*/}"}" "$hash"
}

struo_log_dir() {
  case "$(uname -s)" in
    Darwin)
      printf '%s\n' "$HOME/Library/Logs/Struo"
      ;;
    *)
      printf '%s\n' "$XDG_STATE_HOME/struo/logs"
      ;;
  esac
}

microsandbox_specs_disabled() {
  [ "${STRUO_RUN_MICROSANDBOX_SPECS:-}" != "1" ]
}
