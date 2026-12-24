use std::process::Command;

const HARNESS: &str = r#"
import ast, glob, json, os, pathlib, shutil, subprocess, sys, tempfile

repo = pathlib.Path(sys.argv[1])
struo = pathlib.Path(sys.argv[2])

def dependency_sets(source):
    # Python parses these declarations too, since their arguments are literal.
    calls = [node for node in ast.walk(ast.parse(source)) if isinstance(node, ast.Call)
             and getattr(node.func, 'id', '') == 'cargo_dependencies']
    return [(ast.get_source_segment(source, call),
             {k.arg: ast.literal_eval(k.value) for k in call.keywords}) for call in calls]

def declared(source, name):
    return next(attrs for _, attrs in dependency_sets(source) if attrs['name'] == name)

# The fixture has none of the crates that the other targets compile.
def only_dependency_sets(source):
    return '\n'.join(text + '\n' for text, _ in dependency_sets(source))

with tempfile.TemporaryDirectory() as directory:
    root = pathlib.Path(directory)
    script = root / 'mise/tasks/release/prepare-rust-graph-deps.sh'
    script.parent.mkdir(parents=True)
    shutil.copyfile(repo / script.relative_to(root), script)
    (root / 'struo.star').write_text(only_dependency_sets((repo / 'struo.star').read_text()))
    for name in ['Cargo.toml', 'Cargo.lock', 'crates/demo/Cargo.toml',
                 'third_party/libsqlite3-sys/Cargo.toml']:
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('# ' + name + '\n')
    (root / 'Cargo.lock').write_bytes(b'# large exact input\r\n' * 10000)
    trees = {platform: '' for platform in ['x86_64-unknown-linux-gnu',
             'aarch64-unknown-linux-gnu', 'aarch64-apple-ios', 'wasm32-unknown-unknown']}
    (root / 'fixture-trees.json').write_text(json.dumps(trees))
    tools = root / 'tools'
    tools.mkdir()
    python = tools / 'python3'
    python.write_text('#!' + sys.executable + '\n' + '''import os, sys
if any(arg.startswith(('/dev/fd/', '/proc/')) for arg in sys.argv[1:]):
    raise SystemExit('native Windows tools cannot read shell descriptor paths')
os.execv(sys.executable, [sys.executable, *sys.argv[1:]])
''')
    python.chmod(0o755)
    mise = tools / 'mise'
    mise.write_text('''#!/usr/bin/env python3
import json, os, pathlib, sys
root = pathlib.Path.cwd()
args = sys.argv[1:]
with (root / 'calls').open('a') as log:
    log.write(json.dumps(args) + '\\n')
assert args[:2] == ['exec', '--'], args
if args[2:] == ['rustc', '-vV']:
    print('rustc ' + os.environ.get('FIXTURE_COMPILER', 'fixture') + '\\nhost: ' + os.environ['FIXTURE_HOST'])
elif args[2:4] == ['cargo', 'vendor']:
    (root / 'third_party/rust/vendor').mkdir(parents=True, exist_ok=True)
elif args[2:4] == ['cargo', 'metadata']:
    fixture = root / 'fixture-metadata.json'
    metadata = json.loads(fixture.read_text()) if fixture.exists() else {'packages': [], 'resolve': {'nodes': []}}
    metadata['fixture_args'] = args[4:]
    print(json.dumps(metadata))
elif args[2:4] == ['cargo', 'tree']:
    if os.environ.get('FIXTURE_TREE_FAIL'):
        raise SystemExit('fixture native tree failed')
    platform = args[args.index('--target') + 1]
    members = ['--workspace'] if os.environ.get('FIXTURE_NIF') else []
    expected = ['--color', 'never', *members, '--edges', 'normal,build,dev',
                '--prefix', 'indent', '--charset', 'ascii', '--format', '{p}|{f}',
                '--locked', '--target', platform]
    assert args[4:4 + len(expected)] == expected, args
    print(json.loads((root / 'fixture-trees.json').read_text())[platform], end='')
else:
    raise SystemExit('unexpected native tool call: ' + repr(args))
''')
    mise.chmod(0o755)
    env = dict(os.environ, PATH=str(tools) + os.pathsep + os.environ['PATH'],
               FIXTURE_HOST='x86_64-unknown-linux-gnu')
    def prepare(*args):
        result = subprocess.run(['bash', str(script), *args], cwd=root, env=env,
                                capture_output=True, text=True)
        assert result.returncode == 0, result.stderr
        return result.stderr
    def calls():
        return [json.loads(line) for line in (root / 'calls').read_text().splitlines()]
    def vendor_count():
        return sum(call[2:4] == ['cargo', 'vendor'] for call in calls())
    def check(target=''):
        attrs = declared((root / 'struo.star').read_text(), 'cargo_dependencies')
        paths = {p for pattern in attrs.get('resolver_inputs', attrs['srcs'])
                 for p in glob.glob(pattern, root_dir=root) if (root / p).is_file()}
        snapshots = [attrs['metadata_file'], attrs['host_metadata_file']]
        assert set(snapshots) <= paths, 'snapshots must be declared resolver inputs'
        expected = {p: (root / p).read_bytes().decode('utf-8') for p in paths - set(snapshots)}
        features = sorted(set(attrs.get('features', [])))
        all_features = attrs.get('all_features', False)
        no_default_features = attrs.get('no_default_features', False)
        for host, path in zip([False, True], snapshots):
            if target:
                path = path.removesuffix('.json') + '-' + target + '.json'
            snapshot = json.loads((root / path).read_text())
            assert snapshot['struo_snapshot'] == {
                'inputs': expected,
                'selection': {'features': features, 'all_features': all_features,
                              'no_default_features': no_default_features, 'target': target,
                              'host': host,
                              'host_triple': env['FIXTURE_HOST'] if host or not target else ''}}
            arguments = [
                '--locked', '--format-version', '1', '--filter-platform',
                env['FIXTURE_HOST'] if host or not target else target]
            if features:
                arguments += ['--features', ','.join(features)]
            if all_features:
                arguments += ['--all-features']
            if no_default_features:
                arguments += ['--no-default-features']
            assert snapshot['fixture_args'] == arguments
        return snapshots
    prepare()
    snapshots = check()
    count = vendor_count()
    assert 'reusing prepared dependencies' in prepare()
    assert vendor_count() == count
    for path in snapshots:
        (root / path).unlink()
        prepare()
        check()
    (root / snapshots[0]).write_text('{}')
    prepare()
    check()
    for name in ['Cargo.lock', 'Cargo.toml', 'crates/demo/Cargo.toml',
                 'third_party/libsqlite3-sys/Cargo.toml']:
        count = vendor_count()
        with (root / name).open('a') as file:
            file.write('# changed\n')
        prepare()
        check()
        assert vendor_count() > count, name
    extra = root / 'crates/extra/Cargo.toml'
    extra.parent.mkdir()
    extra.write_text('# newly declared input\n')
    prepare()
    check()
    env['FIXTURE_HOST'] = 'aarch64-unknown-linux-gnu'
    prepare()
    check()
    count = vendor_count()
    env['FIXTURE_COMPILER'] = 'new-compiler-same-host'
    prepare()
    check()
    assert vendor_count() > count
    manifest = root / 'struo.star'
    manifest.write_text(manifest.read_text().replace(
        'host_metadata_file = "third_party/rust/src/host-metadata.json"',
        'host_metadata_file = "third_party/rust/src/host-metadata.json", '
        'features = ["extra", "extra"], all_features = True, no_default_features = True'))
    prepare()
    check()
    target = 'aarch64-apple-ios'
    prepare('--target', target)
    check()
    check(target)
    assert 'reusing prepared dependencies' in prepare('--target', target)
    (root / snapshots[1].replace('.json', '-' + target + '.json')).unlink()
    prepare('--target', target)
    check(target)
    env['FIXTURE_NIF'] = '1'
    assert 'reusing prepared dependencies' not in prepare('--target', target, '--nif')
    del env['FIXTURE_NIF']
    assert 'reusing prepared dependencies' not in prepare('--target', target)
    prepare()
    check()
    versions = {'app': '0.1.0', 'getrandom': '0.2.17', 'js-sys': '0.3.107',
                'serde_derive': '1.0.229', 'syn': '3.0.10', 'wasm-bindgen': '0.2.130',
                'wasm-bindgen-macro': '0.2.130', 'wasm-bindgen-macro-support': '0.2.130',
                'dev-helper': '1.0.0'}
    def identity(name):
        return name + '@' + versions[name]
    edges = {'app': ['getrandom', 'serde_derive', 'wasm-bindgen', 'dev-helper'],
             'getrandom': ['js-sys'], 'serde_derive': ['syn'],
             'wasm-bindgen': ['wasm-bindgen-macro'],
             'wasm-bindgen-macro': ['wasm-bindgen-macro-support'],
             'wasm-bindgen-macro-support': ['syn']}
    packages, nodes = [], []
    for name, version in versions.items():
        packages.append({'id': identity(name), 'name': name, 'version': version,
                         'source': None, 'manifest_path': str(root / name / 'Cargo.toml')})
        deps = [{'name': dep.replace('-', '_'), 'pkg': identity(dep),
                 'dep_kinds': [{'kind': None, 'target': None}]} for dep in edges.get(name, [])]
        if name == 'app':
            deps[0]['dep_kinds'].append({'kind': 'build', 'target': None})
            deps[1]['dep_kinds'][0]['target'] = 'cfg(unix)'
            deps[2]['dep_kinds'][0]['target'] = 'cfg(target_arch = "wasm32")'
            deps[3]['dep_kinds'][0]['kind'] = 'dev'
        nodes.append({'id': identity(name), 'features': ['polluted-platform-union'],
                      'deps': deps, 'dependencies': [dep['pkg'] for dep in deps]})
    (root / 'fixture-metadata.json').write_text(json.dumps({
        'packages': packages, 'workspace_members': [identity('app')],
        'resolve': {'nodes': nodes}}))
    trees['wasm32-unknown-unknown'] = '''app v0.1.0 (/workspace/app)|
|-- getrandom v0.2.17|js,js-sys
|   `-- js-sys v0.3.107|default
`-- wasm-bindgen v0.2.130|default
    `-- wasm-bindgen-macro v0.2.130 (proc-macro) (https://github.com/wasm-bindgen/wasm-bindgen?rev=0123abcd#0123abcd)|
        `-- wasm-bindgen-macro-support v0.2.130 (https://github.com/wasm-bindgen/wasm-bindgen?rev=0123abcd#0123abcd)|
            `-- syn v3.0.10|derive,full,parsing,visit-mut
[build-dependencies]
`-- getrandom v0.2.17|
[dev-dependencies]
`-- dev-helper v1.0.0|test
'''
    trees[env['FIXTURE_HOST']] = '''app v0.1.0 (/workspace/app)|
|-- getrandom v0.2.17|
`-- serde_derive v1.0.229 (proc-macro)|default
    `-- syn v3.0.10|derive,parsing
[build-dependencies]
`-- getrandom v0.2.17| (*)
[dev-dependencies]
`-- dev-helper v1.0.0|test
'''
    (root / 'fixture-trees.json').write_text(json.dumps(trees))
    # Native fixture responses changed without manifest edits, so force a refresh.
    (root / 'third_party/rust/.prepared').unlink()
    prepare('--target', 'wasm32-unknown-unknown')
    check('wasm32-unknown-unknown')
    def normalized(path):
        document = json.loads((root / path).read_text())
        by_name = {node['id'].split('@')[0]: node for node in document['resolve']['nodes']}
        assert {package['name'] for package in document['packages']} == set(by_name)
        assert all('polluted-platform-union' not in node['features'] for node in by_name.values()), 'raw metadata feature union leaked into snapshot'
        return by_name
    wasm = normalized('third_party/rust/src/metadata-wasm32-unknown-unknown.json')
    native = normalized('third_party/rust/src/host-metadata-wasm32-unknown-unknown.json')
    assert set(wasm) == {'app', 'getrandom', 'js-sys', 'wasm-bindgen',
                         'wasm-bindgen-macro', 'wasm-bindgen-macro-support', 'syn', 'dev-helper'}
    assert set(native) == {'app', 'getrandom', 'serde_derive', 'syn', 'dev-helper'}
    assert wasm['getrandom']['features'] == ['js', 'js-sys']
    assert wasm['getrandom']['_struo_host'] == {'features': [], 'deps': []}
    assert wasm['getrandom']['dependencies'] == [identity('js-sys')]
    assert native['getrandom']['features'] == []
    assert native['getrandom']['dependencies'] == []
    assert native['getrandom']['deps'] == []
    assert wasm['syn']['_struo_host'] == {'features': ['derive', 'full', 'parsing', 'visit-mut'], 'deps': []}
    assert native['syn']['_struo_host'] == {'features': ['derive', 'parsing'], 'deps': []}
    for name, child in [('wasm-bindgen-macro', 'wasm-bindgen-macro-support'),
                        ('wasm-bindgen-macro-support', 'syn')]:
        assert [dep['pkg'] for dep in wasm[name]['_struo_host']['deps']] == [identity(child)]
    assert '_struo_host' not in wasm['js-sys']
    assert '_struo_host' not in wasm['dev-helper']
    assert wasm['dev-helper']['features'] == ['test']
    assert wasm['app']['dependencies'] == [identity(n) for n in ['getrandom', 'wasm-bindgen', 'dev-helper']]
    assert native['app']['dependencies'] == [identity(n) for n in ['getrandom', 'serde_derive', 'dev-helper']]
    assert normalized(snapshots[0]) == native
    assert normalized(snapshots[1]) == native
    for platform in [env['FIXTURE_HOST'], 'wasm32-unknown-unknown']:
        tree_calls = [call for call in calls() if call[2:4] == ['cargo', 'tree'] and platform in call]
        assert tree_calls, 'bootstrap must invoke native cargo tree for ' + platform
        assert tree_calls[-1][-4:] == ['--features', 'extra', '--all-features', '--no-default-features']
    sleeper = tools / 'sleep'
    sleeper.write_text('#!/bin/sh\nexit 0\n')
    sleeper.chmod(0o755)
    (root / 'third_party/rust/.prepared').unlink()
    env['FIXTURE_TREE_FAIL'] = '1'
    result = subprocess.run(['bash', str(script), '--target', 'wasm32-unknown-unknown'],
                            cwd=root, env=env, capture_output=True, text=True)
    assert result.returncode != 0, 'failed native tree silently fell back to raw metadata'
    assert 'fixture native tree failed' in result.stderr, result.stderr
    assert not (root / 'third_party/rust/.prepared').exists()
    del env['FIXTURE_TREE_FAIL']
    # Exercise release consumer generation separately from feature mutation cases.
    manifest.write_text(only_dependency_sets((repo / 'struo.star').read_text()))
    compiler = subprocess.check_output(['rustc', '-vV'], text=True)
    compiler_bin = pathlib.Path(subprocess.check_output(
        ['rustc', '--print', 'sysroot'], text=True).strip()) / 'bin'
    env['FIXTURE_HOST'] = next(line.split(': ', 1)[1] for line in compiler.splitlines()
                               if line.startswith('host: '))
    trees[env['FIXTURE_HOST']] = 'demo v0.1.0|\n'
    trees[target] = 'demo v0.1.0|\n'
    (root / 'fixture-trees.json').write_text(json.dumps(trees))
    (root / 'Cargo.toml').write_text('[workspace]\nmembers = ["crates/demo"]\nresolver = "2"\n')
    (root / 'Cargo.lock').write_text('version = 4\n[[package]]\nname = "demo"\nversion = "0.1.0"\n')
    (root / 'crates/demo/Cargo.toml').write_text(
        '[package]\nname = "demo"\nversion = "0.1.0"\nedition = "2021"\n')
    source = root / 'crates/demo/src/lib.rs'
    source.parent.mkdir()
    source.write_text('pub fn value() -> u8 { 42 }\n')
    package_id = 'path+file://' + str(root / 'crates/demo') + '#0.1.0'
    (root / 'fixture-metadata.json').write_text(json.dumps({
        'version': 1, 'workspace_root': str(root), 'workspace_members': [package_id],
        'workspace_default_members': [package_id], 'target_directory': str(root / 'target'),
        'packages': [{'id': package_id, 'name': 'demo', 'version': '0.1.0',
                      'manifest_path': str(root / 'crates/demo/Cargo.toml'),
                      'source': None, 'dependencies': [], 'features': {},
                      'edition': '2021', 'links': None,
                      'targets': [{'name': 'demo', 'kind': ['lib'], 'crate_types': ['lib'],
                                   'src_path': str(source), 'edition': '2021',
                                   'required-features': [], 'doc': True, 'doctest': True,
                                   'test': True}]}],
        'resolve': {'root': None, 'nodes': [{'id': package_id, 'features': [],
                                           'dependencies': [], 'deps': []}]}}))
    writer = script.with_name('write-rust-release-manifests.sh')
    shutil.copyfile(repo / writer.relative_to(root), writer)
    formulas = root / 'third_party/rust/src/formulas/example.rs'
    formulas.parent.mkdir(parents=True, exist_ok=True)
    formulas.write_text('// build input, not resolver provenance\n')
    for bootstrap in [False, True]:
        prepare('--target', target)
        # Preparation refreshes formulas; restore one to test their exclusion.
        formulas.parent.mkdir(parents=True, exist_ok=True)
        formulas.write_text('// build input, not resolver provenance\n')
        args = ['bash', str(writer), '--target', target, '--version', '1.2.3']
        if bootstrap:
            args.append('--bootstrap')
        result = subprocess.run(args, cwd=root, capture_output=True, text=True)
        assert result.returncode == 0, result.stderr
        dependency_name = 'cargo_dependencies_' + ('bootstrap_' if bootstrap else '') + target.replace('.', '_').replace('-', '_')
        attrs = declared(manifest.read_text(), dependency_name)
        assert attrs['target'] == target
        assert 'third_party/rust/src/formulas/**' in attrs['srcs']
        paths = {p for pattern in attrs['resolver_inputs']
                 for p in glob.glob(pattern, root_dir=root) if (root / p).is_file()}
        pair = [attrs['metadata_file'], attrs['host_metadata_file']]
        assert set(pair) <= paths
        expected = {p: (root / p).read_bytes().decode('utf-8') for p in paths - set(pair)}
        assert str(formulas.relative_to(root)) not in expected
        for host, path in zip([False, True], pair):
            binding = json.loads((root / path).read_text())['struo_snapshot']
            assert binding == {'inputs': expected, 'selection': {
                'features': [], 'all_features': False, 'no_default_features': False,
                'target': target, 'host': host,
                'host_triple': env['FIXTURE_HOST'] if host else ''}}
    manifest.write_text(only_dependency_sets(manifest.read_text()))
    importer_env = dict(env, STRUO_CACHE_PROVIDER='local', STRUO_CHANGE_TRACKER='0',
                        XDG_CACHE_HOME=str(root / 'cache'), XDG_STATE_HOME=str(root / 'state'))
    importer_env['PATH'] = str(compiler_bin) + os.pathsep + importer_env['PATH']
    def import_graph():
        result = subprocess.run([str(struo), '--format', 'json', 'query', 'targets'],
                                cwd=root, env=importer_env, capture_output=True, text=True)
        return result, result.stdout + '\n' + result.stderr
    result, diagnostic = import_graph()
    assert result.returncode == 0, diagnostic
    assert dependency_name in diagnostic and 'cargo_dependencies' in diagnostic, diagnostic
    host_snapshot = root / pair[1]
    retained_snapshot = host_snapshot.read_text()
    invalid_snapshot = json.loads(retained_snapshot)
    invalid_snapshot['struo_snapshot']['selection']['host_triple'] = 'wrong-compiler-host'
    host_snapshot.write_text(json.dumps(invalid_snapshot))
    result, diagnostic = import_graph()
    assert result.returncode != 0, 'importer accepted wrong target host provenance: ' + diagnostic
    assert 'host_triple' in diagnostic and 'does not match' in diagnostic, diagnostic
    assert dependency_name in diagnostic, diagnostic
    host_snapshot.write_text(retained_snapshot)
    with (root / 'Cargo.lock').open('a') as file:
        file.write('# stale bootstrap input\n')
    result, diagnostic = import_graph()
    assert result.returncode != 0, 'importer accepted stale snapshot: ' + diagnostic
    assert 'stale relative to' in diagnostic and 'Cargo.lock' in diagnostic, diagnostic
    prepare('--target', target)
    result, diagnostic = import_graph()
    assert result.returncode == 0, diagnostic
print('bootstrap snapshot provenance, host/target separation, reuse and invalidation: PASS')
print('actual release writer target/host provenance and Struo import/stale rejection: PASS')
"#;

#[test]
fn bootstrap_snapshots_bind_exact_inputs_and_selection() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("python3")
        .args(["-c", HARNESS])
        .arg(root)
        .arg(env!("CARGO_BIN_EXE_struo"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
