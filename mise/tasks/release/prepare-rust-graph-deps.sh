#!/usr/bin/env bash
#MISE description="Materialize Cargo-resolved Rust dependencies for Struo graph builds"
#USAGE flag "--target <target>" help="Optional Rust target triple for metadata resolution"
#USAGE flag "--nif" help="Include the dependencies of the Erlang library, which only compile without panic=abort"
set -euo pipefail

target=""
members=()
while (($# > 0)); do
  case "$1" in
    --target)
      target="${2}"
      shift 2
      ;;
    --nif)
      members=(--workspace)
      shift
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

if [[ -n "${target}" && ! "${target}" =~ ^[A-Za-z0-9_.-]+$ ]]; then
  echo "--target must be a Rust target triple" >&2
  exit 1
fi

for tool in jq mise python3; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "${tool} is required" >&2
    exit 1
  fi
done

if command -v sha256sum >/dev/null 2>&1; then
  sha256=(sha256sum)
else
  sha256=(shasum -a 256)
fi

compiler="$(mise exec -- rustc -vV)"
host="$(awk '/^host: / {print $2}' <<<"${compiler}")"
if [[ -z "${host}" ]]; then
  echo "rustc -vV did not report a compiler host" >&2
  exit 1
fi
mkdir -p third_party/rust
temporary_dir="$(mktemp -d third_party/rust/.snapshot.XXXXXX)"
trap 'rm -rf "${temporary_dir}"' EXIT
snapshot_context="$(python3 - <<'PY'
import ast, glob, json, pathlib
# The declaration is a call with literal arguments, which Python parses too.
calls = (node for node in ast.walk(ast.parse(pathlib.Path('struo.star').read_text()))
         if isinstance(node, ast.Call) and getattr(node.func, 'id', '') == 'cargo_dependencies')
declared = ({k.arg: ast.literal_eval(k.value) for k in call.keywords} for call in calls)
attrs = next(target for target in declared if target['name'] == 'cargo_dependencies')
snapshots = [attrs['metadata_file'], attrs['host_metadata_file']]
patterns = attrs.get('resolver_inputs') or attrs['srcs']
paths = {pathlib.Path(p) for pattern in patterns for p in glob.glob(pattern, recursive=True)
         if pathlib.Path(p).is_file()}
paths.difference_update(pathlib.Path(p) for p in snapshots)
print(json.dumps({'inputs': {p.as_posix(): p.read_bytes().decode('utf-8') for p in sorted(paths)},
                  'selection': {'features': sorted(set(attrs.get('features', []))),
                                'all_features': attrs.get('all_features', False),
                                'no_default_features': attrs.get('no_default_features', False),
                                'target': attrs.get('target', '')},
                  'snapshots': snapshots}, sort_keys=True))
PY
)"
printf '%s' "${snapshot_context}" > "${temporary_dir}/context.json"
base_snapshot_files=()
while IFS= read -r path; do
  base_snapshot_files+=("${path}")
done < <(jq -br '.snapshots[]' <<<"${snapshot_context}")
snapshot_files=("${base_snapshot_files[@]}")
if [[ -n "${target}" ]]; then
  for path in "${base_snapshot_files[@]}"; do
    snapshot_files+=("${path%.json}-${target}.json")
  done
fi
snapshot_digest() {
  local path
  for path in "${snapshot_files[@]}"; do
    [[ -f "${path}" ]] || return 1
  done
  "${sha256[@]}" "${snapshot_files[@]}" | "${sha256[@]}" | awk '{print $1}'
}

fingerprint="$(
  {
    printf '%s\n' "${target}" "${members[*]-}" "${compiler}" "${snapshot_context}"
    "${sha256[@]}" Cargo.lock Cargo.toml crates/*/Cargo.toml "${BASH_SOURCE[0]}"
    find third_party/libsqlite3-sys -type f -exec "${sha256[@]}" {} + | LC_ALL=C sort
  } | "${sha256[@]}" | awk '{print $1}'
)"
prepared_file="third_party/rust/.prepared"
snapshot_hash="$(snapshot_digest || true)"
if [[ -n "${snapshot_hash}" && -d third_party/rust/vendor && -f "${prepared_file}" && "$(cat "${prepared_file}")" == "$(printf '%s\n%s' "${fingerprint}" "${snapshot_hash}")" ]]; then
  echo "prepare-rust-graph-deps: reusing prepared dependencies" >&2
  exit 0
fi
rm -f "${prepared_file}"

export CARGO_NET_RETRY="${CARGO_NET_RETRY:-10}"

retry_command() {
  local description="$1"
  shift

  local attempt=1
  local max_attempts=3
  while true; do
    if "$@"; then
      return 0
    fi
    if ((attempt >= max_attempts)); then
      return 1
    fi
    echo "${description} failed; retrying (${attempt}/${max_attempts})" >&2
    sleep $((attempt * 5))
    attempt=$((attempt + 1))
  done
}

cargo_vendor() {
  mise exec -- cargo vendor --locked --versioned-dirs third_party/rust/vendor >/dev/null
}

rm -rf third_party/rust/vendor
mkdir -p third_party/rust
retry_command "cargo vendor" cargo_vendor
cp -R third_party/libsqlite3-sys third_party/rust/vendor/libsqlite3-sys-0.30.1

metadata_args=(metadata --locked --format-version 1 --filter-platform "${host}")
features="$(jq -br '.selection.features | join(",")' <<<"${snapshot_context}")"
if [[ -n "${features}" ]]; then
  metadata_args+=(--features "${features}")
fi
if [[ "$(jq -br '.selection.all_features' <<<"${snapshot_context}")" == true ]]; then
  metadata_args+=(--all-features)
fi
if [[ "$(jq -br '.selection.no_default_features' <<<"${snapshot_context}")" == true ]]; then
  metadata_args+=(--no-default-features)
fi

cargo_metadata() {
  local raw_metadata tree
  raw_metadata="$(mise exec -- cargo "${metadata_args[@]}")" || return 1
  tree="$(mise exec -- cargo tree --color never "${members[@]+"${members[@]}"}" --edges normal,build,dev \
    --prefix indent --charset ascii --format '{p}|{f}' --locked \
    --target "${metadata_args[5]}" "${metadata_args[@]:6}")" || return 1
  printf '%s' "${raw_metadata}" > "${temporary_dir}/metadata.json"
  printf '%s' "${tree}" > "${temporary_dir}/tree.txt"
  python3 - "${temporary_dir}/metadata.json" "${temporary_dir}/tree.txt" <<'PY'
import json, pathlib, sys

metadata = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding='utf-8'))
tree = pathlib.Path(sys.argv[2]).read_text(encoding='utf-8')
versions = {package['id']: package['name'] + '@' + package['version']
            for package in metadata.get('packages') or []}
resolve = metadata.get('resolve') or {}
platform_features, platform_edges, host_features, host_edges = {}, set(), {}, set()
ancestors, host_context, sections = [], [], []
for line in tree.splitlines():
    content = line.lstrip('|`- ')
    depth = (len(line) - len(content)) // 4
    if content in ['[build-dependencies]', '[dev-dependencies]']:
        sections = sections[:depth] + [content]
        continue
    package, separator, features = content.partition('|')
    words = package.split(' ')
    if not separator or len(words) < 2:
        continue
    features = features.removesuffix(' (*)')
    key = words[0] + '@' + words[1].removeprefix('v')
    ancestors = ancestors[:depth] + [key]
    host = len(words) > 2 and words[2] == '(proc-macro)'
    if depth > 0:
        edge = (ancestors[depth - 1], key)
        platform_edges.add(edge)
        host = host or host_context[depth - 1] or sections[depth - 1] == '[build-dependencies]'
        if host:
            host_edges.add(edge)
    host_context = host_context[:depth] + [host]
    sections = sections[:depth] + ['']
    enabled = platform_features.setdefault(key, set())
    host_enabled = host_features.setdefault(key, set()) if host else set()
    for feature in features.split(','):
        if feature:
            enabled.add(feature)
            host_enabled.add(feature)
nodes = []
for node in resolve.get('nodes') or []:
    key = versions.get(node.get('id'), '')
    if key not in platform_features:
        continue
    node['features'] = sorted(platform_features[key])
    node['deps'] = [dep for dep in node.get('deps') or []
                    if (key, versions.get(dep.get('pkg'), '')) in platform_edges]
    node['dependencies'] = [dep for dep in node.get('dependencies') or []
                            if (key, versions.get(dep, '')) in platform_edges]
    if key in host_features:
        node['_struo_host'] = {
            'features': sorted(host_features[key]),
            'deps': [dep for dep in node['deps']
                     if (key, versions.get(dep.get('pkg'), '')) in host_edges],
        }
    nodes.append(node)
resolve['nodes'] = nodes
metadata['resolve'] = resolve
metadata['packages'] = [package for package in metadata.get('packages') or []
                        if versions.get(package.get('id')) in platform_features]
json.dump(metadata, sys.stdout)
PY
}

metadata="$(retry_command "cargo metadata" cargo_metadata)"
write_snapshot() {
  local path="$1" selection_target="$2" is_host="$3" payload="$4"
  mkdir -p "$(dirname "${path}")"
  jq --slurpfile contexts "${temporary_dir}/context.json" --arg target "${selection_target}" \
    --arg host_triple "${host}" --argjson host "${is_host}" '
    $contexts[0] as $context |
    .struo_snapshot = {
      inputs: $context.inputs,
      selection: ($context.selection + {
        target: $target, host: $host,
        host_triple: (if $host or $target == "" then $host_triple else "" end)
      })
    }' <<<"${payload}" > "${path}.tmp"
  mv "${path}.tmp" "${path}"
}
base_target="$(jq -br '.selection.target' <<<"${snapshot_context}")"
if [[ -n "${base_target}" ]]; then
  echo "root cargo_dependencies must use the compiler host; explicit targets use --target" >&2
  exit 1
fi
write_snapshot "${snapshot_files[0]}" "" false "${metadata}"
write_snapshot "${snapshot_files[1]}" "" true "${metadata}"
if [[ -n "${target}" ]]; then
  metadata_args[5]="${target}"
  target_metadata="$(retry_command "target cargo metadata" cargo_metadata)"
  write_snapshot "${snapshot_files[2]}" "${target}" false "${target_metadata}"
  write_snapshot "${snapshot_files[3]}" "${target}" true "${metadata}"
  metadata="${target_metadata}"
fi

# cargo vendor includes every platform in Cargo.lock. Keep the union so a
# cross-build still has the sources of its host tools.
python3 - "${snapshot_files[@]}" <<'PY'
import json, pathlib, shutil, sys

keep = {f"{package['name']}-{package['version']}"
        for snapshot in sys.argv[1:]
        for package in json.loads(pathlib.Path(snapshot).read_bytes())['packages']}
for checksum in pathlib.Path('third_party/rust/vendor').glob('*/.cargo-checksum.json'):
    if checksum.parent.name not in keep:
        shutil.rmtree(checksum.parent)
PY

schlussel_manifest="$(
  jq -br '
    .packages[]
    | select(.name == "schlussel")
    | select(.source | startswith("git+"))
    | .manifest_path
  ' <<<"${metadata}" | head -n 1
)"

rm -rf third_party/rust/src/formulas
if [[ -n "${schlussel_manifest}" && "${schlussel_manifest}" != "null" ]]; then
  schlussel_root="$(cd "$(dirname "${schlussel_manifest}")/../.." && pwd)"
  if [[ -d "${schlussel_root}/src/formulas" ]]; then
    mkdir -p third_party/rust/src
    cp -R "${schlussel_root}/src/formulas" third_party/rust/src/formulas
  fi
fi

# Keep the staged agentd inside the crate so it travels with the build
# script's declared inputs, including when a worker executes it.
microsandbox_version="$(
  jq -br '
    .packages[]
    | select(.name == "microsandbox-filesystem")
    | .version
  ' <<<"${metadata}" | head -n 1
)"
if [[ -n "${microsandbox_version}" && "${microsandbox_version}" != "null" ]]; then
  case "${target}" in
    aarch64-apple-darwin|arm64-apple-darwin) agentd_arch="aarch64" ;;
    x86_64-*) agentd_arch="x86_64" ;;
    aarch64-*) agentd_arch="aarch64" ;;
    "")
      host_arch="$(uname -m)"
      case "${host_arch}" in
        arm64|aarch64) agentd_arch="aarch64" ;;
        x86_64|amd64) agentd_arch="x86_64" ;;
        *) agentd_arch="" ;;
      esac
      ;;
    *) agentd_arch="" ;;
  esac
  if [[ -n "${agentd_arch}" ]]; then
    agentd_url="https://github.com/superradcompany/microsandbox/releases/download/v${microsandbox_version}/agentd-${agentd_arch}"
    agentd_dir="third_party/rust/vendor/microsandbox-filesystem-${microsandbox_version}/build"
    mkdir -p "${agentd_dir}"
    echo "prepare-rust-graph-deps: fetching ${agentd_url}" >&2
    fetch_agentd() {
      curl --fail --location --silent --show-error \
        --retry 5 --retry-max-time 300 --connect-timeout 30 --max-time 120 \
        --output "${agentd_dir}/agentd.tmp" \
        "${agentd_url}"
    }
    retry_command "download agentd" fetch_agentd
    mv "${agentd_dir}/agentd.tmp" "${agentd_dir}/agentd"
    chmod +x "${agentd_dir}/agentd"
    # The upstream build script only consults the pre-staged binary when it
    # detects a CI environment; under Struo's hermetic execution neither the
    # `CI` nor the `GITHUB_ACTIONS` markers necessarily reach the child
    # process, so patch the build script to consult the local file
    # unconditionally. The download branch stays as a fallback.
    python3 - "${microsandbox_version}" <<'PY'
import hashlib, json, pathlib, sys

vendor = pathlib.Path('third_party/rust/vendor')
def patch(crate, file, replacements):
    root = vendor / f'{crate}-{sys.argv[1]}'
    path = root / file
    source = path.read_text()
    for old, new in replacements:
        if source.count(old) != 1:
            raise SystemExit(f'expected one {old!r} in {path}')
        source = source.replace(old, new)
    path.write_text(source)
    checksum = root / '.cargo-checksum.json'
    data = json.loads(checksum.read_text())
    data['files'][file] = hashlib.sha256(path.read_bytes()).hexdigest()
    checksum.write_text(json.dumps(data, separators=(',', ':')))

patch('microsandbox-filesystem', 'build.rs', [
    ('if std::env::var_os("CI").is_some() || std::env::var_os("GITHUB_ACTIONS").is_some() {', 'if true {'),
    ('PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")', 'PathBuf::from(".")'),
    ('fn main() {', 'fn main() {\n    println!("cargo:rerun-if-changed=build/agentd");'),
])

# The vendored crate has no enclosing upstream Cargo workspace. Its CI-only
# lookup always returns None, but env! would embed the producer's source path
# in the shipped library and invalidate every downstream crate in a clone.
if (vendor.parent / 'Cargo.toml').exists():
    raise SystemExit('unexpected Cargo workspace above vendored Microsandbox')
lookup = '''    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir.parent()?.parent()?;
    if !workspace_root.join("Cargo.toml").is_file() {
        return None;
    }
    Some(workspace_root.join("build"))'''
for file in ('build.rs', 'lib/setup/download.rs'):
    patch('microsandbox', file, [(lookup, '    None')])
PY
  fi
fi

printf '%s\n%s\n' "${fingerprint}" "$(snapshot_digest)" > "${prepared_file}"
