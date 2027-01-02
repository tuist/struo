#!/usr/bin/env python3
"""Build a Laravel Rust project from a fresh clone with Cargo, cached Cargo and Struo.

  bench.py OUT --struo NAME=/path/to/struo [--struo NAME=...] [--rounds 6]
           [--project laravel]
           [--cases cargo:same,cargo:leaf,...] [--cpus 0-3] [--pause 60]

A case is TOOL:EDIT. EDIT says what changed since the commit that filled the
caches: `same` nothing, `leaf` a constant in a crate that no other library
uses, and the project's other names a new public function in a shared crate.

  laravel     the framework's library. `leaf` is its facade crate, `http` the
              crate commits change most, `core` one most others depend on
  halogen     the demo application of an admin panel built on the framework.
              `leaf` is the application, `engine` the panel's main crate
  halogen-shop  the same with its smaller shop application

  cargo       Cargo's defaults, no cache
  cargo-ci    the same with CARGO_INCREMENTAL=0, as the project's CI sets it
  cargo-deps  cargo-ci after downloading an archive of built dependencies,
              which is what the project's CI restores with rust-cache
  sccache     cargo-ci with sccache and a remote S3 cache, procedural macros
              included, and with 16 jobs so more downloads overlap
  sccache-deps  sccache after downloading the archive of built dependencies
  NAME        that Struo binary with a remote S3 cache
  NAME-cold   that Struo binary without a remote cache

Every sample starts from a new clone, home and local cache. After the first
build and a pause it edits the leaf again in the same checkout and builds once
more. Remote caches start from the unedited commit each time and sit behind
proxy.mjs. OUT is refused if a sample in it would be written twice.
"""
import argparse, atexit, functools, hashlib, json, os, platform, re, secrets, shutil, signal, socket
import subprocess, sys, time, urllib.request
from pathlib import Path

here = Path(__file__).resolve().parent
proxy_script = here.parent / 'proxy.mjs'
RUST = '1.100.1'
# `root` holds the Cargo workspace. `plain` is a version the unedited library contains, if it has one.
PROJECTS = {
    'laravel': {
        'url': 'https://github.com/laravel/rust-framework.git', 'revision': 'ae98a69b4e90fe634950b6e7e59cb7366fa7c67a', 'root': '.',
        'build': ['-p', 'laravel-rust', '--lib', '--features', 'database-sqlite'], 'target': 'cargo_laravel_rust',
        'rlib': 'liblaravel.rlib', 'struo_rlib': 'liblaravel-CARGO_LARAVEL_RUST.rlib', 'plain': '0.7.0',
        'leaf': ('src/lib.rs', 'pub const VERSION: &str = env!("CARGO_PKG_VERSION");', 'pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-leaf");'),
        'shared': {'http': 'crates/http/src/lib.rs', 'core': 'crates/core/src/lib.rs'},
    },
    'halogen': {
        'url': 'https://github.com/halogenhq/halogen.git', 'revision': 'fbb94d783ddd0dfadc26b4eb65c974466eca2d30', 'root': 'rust',
        'build': ['-p', 'halogen-demo', '--lib'], 'target': 'cargo_halogen_demo',
        'rlib': 'libapp.rlib', 'struo_rlib': 'libapp-CARGO_HALOGEN_DEMO.rlib', 'plain': '',
        'leaf': ('rust/examples/demo/src/lib.rs', 'pub use app::{configure, create};', 'pub use app::{configure, create};\n\n/// Added by the benchmark.\npub const BENCHMARK: &str = "benchmark-leaf";'),
        'shared': {'engine': 'rust/halogen/src/lib.rs'},
    },
}
PROJECTS['halogen-shop'] = PROJECTS['halogen'] | {
    'build': ['-p', 'halogen-shop', '--lib'], 'target': 'cargo_halogen_shop', 'struo_rlib': 'libapp-CARGO_HALOGEN_SHOP.rlib',
    'leaf': ('rust/examples/shop/src/lib.rs', 'pub use app::{configure, configure_with, create};', 'pub use app::{configure, configure_with, create};\n\n/// Added by the benchmark.\npub const BENCHMARK: &str = "benchmark-leaf";'),
}
DOWNLOADS = {
    'rustfs': ('https://github.com/rustfs/rustfs/releases/download/1.1.0/rustfs-linux-x86_64-gnu-v1.1.0.zip',
               '09ff3c593fea638645f071605716335203fc10c4fa6ee7b3855dc3be14819068'),
    'sccache': ('https://github.com/mozilla/sccache/releases/download/v0.23.0/sccache-v0.23.0-x86_64-unknown-linux-musl.tar.gz', None),
}
UPSTREAM, PROXY = 18093, 18094
SCCACHE = ('sccache', 'sccache-deps')
# sccache's bucket can hold the archive too, so one server serves both.
ARCHIVE = {'cargo-deps': 'deps.tar.zst', 'sccache-deps': 'cache/deps.tar.zst'}

ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
ap.add_argument('out', type=lambda p: Path(p).resolve())
ap.add_argument('--struo', action='append', default=[], metavar='NAME=PATH')
ap.add_argument('--project', choices=PROJECTS, default='laravel')
ap.add_argument('--rounds', type=int, default=6)
ap.add_argument('--first-round', type=int, default=1)
ap.add_argument('--cases')
ap.add_argument('--cpus', default='0-3')
ap.add_argument('--pause', type=float, default=60)
ap.add_argument('--rtt-ms', type=float, default=50)
ap.add_argument('--sccache-jobs', type=int, default=16)
ap.add_argument('--mbit', type=float, default=200)
ap.add_argument('--server', type=lambda p: Path(p).resolve(), help='where the cache server keeps its data, by default OUT')
args = ap.parse_args()
args.server = args.server or args.out
project = PROJECTS[args.project]
struos = dict(item.split('=', 1) for item in args.struo)
fixture = here.parent / args.project.split('-')[0] / 'fixture.star'
out, results = args.out, args.out / 'results'
work, client, store = out / 'work', out / 'client', args.server / 'store'
cargo_root = work / project['root']
key, secret = 'benchmark', secrets.token_hex(24)


def cpu_set(text):
    parts = [p.split('-') for p in text.split(',')]
    return {n for p in parts for n in range(int(p[0]), int(p[-1]) + 1)}


def run(*cmd, **kw):
    return subprocess.run([str(c) for c in cmd], check=True, **kw)


def capture(*cmd, **kw):
    return run(*cmd, capture_output=True, text=True, **kw).stdout.strip()


def sha256(path):
    with open(path, 'rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def fetch(name):
    url, expected = DOWNLOADS[name]
    if expected is None:
        expected = urllib.request.urlopen(url + '.sha256').read().decode().split()[0]
    folder = out / 'tools' / name
    folder.mkdir(parents=True)
    archive = folder / url.rsplit('/', 1)[1]
    urllib.request.urlretrieve(url, archive)
    if sha256(archive) != expected:
        sys.exit(f'{url}: checksum mismatch')
    shutil.unpack_archive(archive, folder)
    archive.unlink()
    binary = next(p for p in folder.rglob(name) if p.is_file())
    binary.chmod(0o755)
    return binary


def setup():
    out.mkdir(parents=True, exist_ok=True)
    args.server.mkdir(parents=True, exist_ok=True)
    results.mkdir(exist_ok=True)
    if not (out / 'source').exists():
        run('git', 'init', '-q', out / 'source')
        run('git', '-C', out / 'source', 'fetch', '-q', '--depth=1', project['url'], project['revision'])
        run('git', '-C', out / 'source', 'checkout', '-qb', 'bench', 'FETCH_HEAD')
        for name in DOWNLOADS:
            fetch(name)
    if capture('git', '-C', out / 'source', 'rev-parse', 'HEAD') != project['revision']:
        sys.exit('the source is not at the pinned revision')
    for name, path in struos.items():
        folder = out / 'tools' / f'struo-{name}'
        if not folder.exists():
            folder.mkdir()
            for file in Path(path).resolve().parent.glob('struo*'):
                if file.name == Path(path).name or file.name == 'struo-toolchain-guard':
                    shutil.copy2(file, folder / ('struo' if file.name == Path(path).name else file.name))
    meta = {
        'started': time.strftime('%FT%TZ', time.gmtime()), 'argv': sys.argv[1:], 'project': args.project, 'revision': project['revision'],
        'platform': platform.platform(), 'os': dict(platform.freedesktop_os_release())['PRETTY_NAME'],
        'cpu': next(l.split(':')[1].strip() for l in open('/proc/cpuinfo') if l.startswith('model name')),
        'cpus': sorted(cpu_set(args.cpus)), 'memory_kib': int(open('/proc/meminfo').readline().split()[1]),
        'filesystem': capture('stat', '-f', '-c', '%T', out), 'server_filesystem': capture('stat', '-f', '-c', '%T', args.server), 'rustc': capture(rust('rustc'), '-vV'), 'cargo': capture(rust('cargo'), '-V'),
        'node': capture(node(), '--version'), 'sccache': capture(tool('sccache'), '--version'),
        'struo': {n: {'version': capture(struo(n), '--version'), 'sha256': sha256(struo(n))} for n in struos},
        'harness': {f.name: sha256(f) for f in [*sorted(here.iterdir()), fixture, proxy_script] if f.is_file()}, 'network': {'rtt_ms': args.rtt_ms, 'mbit': args.mbit},
        'pause': args.pause, 'sccache_jobs': args.sccache_jobs, 'cases': [':'.join(c) for c in cases],
        'rounds': list(range(args.first_round, args.first_round + args.rounds)),
    }
    with open(results / 'meta.jsonl', 'a') as f:
        f.write(json.dumps(meta) + '\n')


@functools.cache
def rust(name):
    return capture('rustup', 'which', '--toolchain', RUST, name)


@functools.cache
def node():
    return capture('node', '-p', 'process.execPath')


def tool(name):
    return next(p for p in (out / 'tools' / name).rglob(name) if p.is_file())


def struo(name):
    return out / 'tools' / f'struo-{name}' / 'struo'


def environment(name, remote):
    """Only what a build needs, so nothing from the caller changes one tool."""
    path = [Path(rust('cargo')).parent, Path(shutil.which('rustup')).parent, '/usr/bin', '/bin']
    env = {
        'PATH': ':'.join(map(str, path)), 'HOME': client, 'CARGO_HOME': client / 'cargo', 'TMPDIR': client / 'tmp',
        'XDG_STATE_HOME': client / 'state', 'XDG_CACHE_HOME': client / 'cache', 'XDG_RUNTIME_DIR': client / 'runtime',
        'XDG_CONFIG_HOME': client / 'config', 'RUSTUP_HOME': capture('rustup', 'show', 'home'), 'RUSTUP_TOOLCHAIN': RUST,
        'LANG': 'C.UTF-8', 'AWS_ACCESS_KEY_ID': key, 'AWS_SECRET_ACCESS_KEY': secret, 'AWS_REGION': 'us-east-1',
    }
    if name in ('cargo-ci', 'cargo-deps', 'sccache', 'sccache-deps'):
        env['CARGO_INCREMENTAL'] = '0'
    if name in SCCACHE:
        env |= {'RUSTC_WRAPPER': tool('sccache'), 'SCCACHE_DIR': client / 'cache/sccache', 'SCCACHE_BUCKET': 'cache',
                'SCCACHE_REGION': 'us-east-1', 'SCCACHE_ENDPOINT': f'http://127.0.0.1:{PROXY}', 'SCCACHE_S3_USE_SSL': 'false', 'SCCACHE_CACHE_PROC_MACROS': '1',
                'CARGO_BUILD_JOBS': str(args.sccache_jobs)}
    if name in struos or name.endswith('-cold'):
        env['STRUO_LOG'] = 'debug'
    if name in struos and remote:
        folder = client / 'config/struo'
        folder.mkdir(parents=True, exist_ok=True)
        (folder / 'config.toml').write_text(f'''[infrastructures.benchmark]
kind = "object_store"
url = "s3://cache/struo"
options = {{ endpoint = "http://127.0.0.1:{PROXY}", region = "us-east-1", allow_http = "true" }}
[infrastructure.cache]
provider = "benchmark"
''')
    return {k: str(v) for k, v in env.items()}


def wait_for(port, path='/'):
    for _ in range(240):
        try:
            urllib.request.urlopen(f'http://127.0.0.1:{port}{path}', timeout=1)
            return
        except OSError:
            time.sleep(.25)
    sys.exit(f'the server on port {port} is not ready')


def upload(file, path):
    """Put a file in the cache server, or create a bucket without one."""
    body = ['-T', file] if file else ['-X', 'PUT']
    run('curl', '-fsS', '--aws-sigv4', 'aws:amz:us-east-1:s3', '-u', f'{key}:{secret}', *body, f'http://127.0.0.1:{UPSTREAM}/{path}')


class Remote:
    """A cache server behind the simulated network."""
    def __init__(self, name, log, shaped=True, files=None):
        self.log = log
        for port in (UPSTREAM, PROXY):
            with socket.socket() as probe:
                if probe.connect_ex(('127.0.0.1', port)) == 0:
                    sys.exit(f'port {port} is already in use')
        if files:
            server = [sys.executable, '-m', 'http.server', UPSTREAM, '--bind', '127.0.0.1', '--directory', files]
        else:
            store.mkdir(exist_ok=True)
            server = [tool('rustfs'), 'server', '--address', f'127.0.0.1:{UPSTREAM}', store]
        env = os.environ | {'RUSTFS_ACCESS_KEY': key, 'RUSTFS_SECRET_KEY': secret}
        rtt, mbit = (args.rtt_ms, args.mbit) if shaped else (0, 0)
        proxy = [node(), proxy_script, '--listen', PROXY, '--upstream', UPSTREAM, '--log', log, '--rtt-ms', rtt, '--mbit', mbit]
        with open(out / 'server.log', 'a') as sink:
            self.processes = [subprocess.Popen([str(c) for c in cmd], env=env, stdout=sink, stderr=sink) for cmd in (server, proxy)]
        atexit.register(self.stop)
        wait_for(UPSTREAM, '/' if files else '/health/ready')
        time.sleep(1)
        if any(p.poll() is not None for p in self.processes):
            sys.exit(f'the cache server or its proxy stopped, see {out}/server.log')
        if name == 'seed' and not files:
            upload(None, 'cache')

    def requests(self, start=0):
        lines = self.log.read_text().splitlines() if self.log.exists() else []
        return [json.loads(line) for line in lines[start:]]

    def stop(self):
        for p in reversed(self.processes):
            p.terminate()
            p.wait()
        self.processes = []
        atexit.unregister(self.stop)


def end_leftovers():
    """End daemons, watchers and background compilers of the last sample."""
    mark = f'HOME={client}'.encode()
    for path in Path('/proc').glob('[0-9]*'):
        try:
            if mark in (path / 'environ').read_bytes().split(b'\0'):
                os.kill(int(path.name), signal.SIGKILL)
        except (OSError, ValueError):
            pass


def fresh():
    end_leftovers()
    for path in (work, client, store):
        shutil.rmtree(path, ignore_errors=True)
        if path.exists():
            sys.exit(f'{path} could not be removed')
    for name in ('tmp', 'runtime'):
        (client / name).mkdir(parents=True, mode=0o700)
    run('git', 'clone', '-q', '--no-hardlinks', out / 'source', work)
    shutil.copy(fixture, work / 'struo.star')


def substitute(path, old, new):
    text = (work / path).read_text()
    if text.count(old) != 1:
        sys.exit(f'{path}: the text to edit is not there exactly once')
    (work / path).write_text(text.replace(old, new))


def edit(kind):
    """Change the source and return the text the library must then contain."""
    if kind == 'leaf':
        substitute(*project['leaf'])
        return leaf_text()
    if kind in project['shared']:
        with open(work / project['shared'][kind], 'a') as f:
            f.write('\n/// Added by the benchmark.\npub fn benchmark_edit() -> u32 {\n    1\n}\n')
    return project['plain']


def leaf_text():
    return f"{project['plain'] or 'benchmark'}-leaf"


def edit_again(kind):
    if kind == 'leaf':
        substitute(project['leaf'][0], '-leaf"', '-leaf2"')
        return leaf_text() + '2'
    return edit('leaf')


def ticks():
    with open('/proc/stat') as f:
        lines = [line.split() for line in f if re.match(r'cpu\d', line)]
    chosen = cpu_set(args.cpus)
    return [sum(int(l[i]) for l in lines if int(l[0][3:]) in chosen) for i in range(1, 9)]


def command(name, env):
    if name.removesuffix('-cold') in struos:
        return [struo(name.removesuffix('-cold')), 'build', project['target'], '--format', 'json']
    build = [rust('cargo'), 'build', '--locked', *project['build']]
    if name.endswith('-deps') and not (cargo_root / 'target').exists():
        # What a CI job does before it builds: download the archive and unpack it.
        script = 'set -euo pipefail; curl -fsS --aws-sigv4 aws:amz:us-east-1:s3 -u "$AWS_ACCESS_KEY_ID:$AWS_SECRET_ACCESS_KEY" "$1" | zstd -dcq --long=30 | tar -x -C "$2"; shift 2; exec "$@"'
        return ['/bin/bash', '-c', script, 'restore', f'http://127.0.0.1:{PROXY}/{ARCHIVE[name]}', out, *build]
    return build


def build(label, name, version, env, remote=None, counted=0):
    """Time one build, then check and keep what it did.

    Requests between `counted` and the start belong to what ran in the background.
    """
    seen = len(remote.requests()) if remote else 0
    before, wall = ticks(), time.time()
    start = time.monotonic_ns()
    with open(results / f'{label}.out', 'x') as stdout, open(results / f'{label}.err', 'x') as stderr:
        status = subprocess.run([str(c) for c in command(name, env)], cwd=work if name.removesuffix('-cold') in struos else cargo_root, env=env, stdout=stdout, stderr=stderr).returncode
    ms = (time.monotonic_ns() - start) // 1_000_000
    spent = [b - a for a, b in zip(before, ticks())]
    row = {'label': label, 'tool': name, 'ms': ms, 'status': status, 'steal_pct': round(100 * spent[7] / max(1, sum(spent)), 2),
           'started': time.strftime('%FT%TZ', time.gmtime(wall))}
    errors = (results / f'{label}.err').read_text()
    if name.removesuffix('-cold') in struos:
        lib = work / '.struo/out' / project['target'] / project['struo_rlib']
        logs = [p for p in (client / 'state/struo/logs').glob('*.log') if p.stat().st_mtime >= wall - 1]
        log = max(logs, key=lambda p: p.stat().st_size)
        shutil.copy(log, results / f'{label}.log')
        fields = [json.loads(line)['fields'] for line in log.read_text().splitlines()]
        actions = [f for f in fields if f.get('message') == 'completed cacheable declared graph action']
        row |= {'hits': sum(a['cache'] == 'hit' for a in actions), 'misses': sum(a['cache'] == 'miss' for a in actions), 'actions': len(actions)}
    else:
        lib = cargo_root / 'target/debug' / project['rlib']
        row |= {'compiled': len(re.findall(r'^\s*Compiling ', errors, re.M)), 'crates_downloaded': len(re.findall(r'^\s*Downloaded \S+ v', errors, re.M))}
        if name in SCCACHE:
            stats = json.loads(capture(tool('sccache'), '--show-stats', '--stats-format', 'json', env=env))['stats']
            row |= {'hits': sum(stats['cache_hits']['counts'].values()), 'misses': sum(stats['cache_misses']['counts'].values())}
            run(tool('sccache'), '--zero-stats', env=env, capture_output=True)
    if remote:
        time.sleep(.5)
        new = remote.requests(seen)
        row |= {'requests': len(new), 'background_requests': seen - counted, 'connections': len({r['conn'] for r in new}), 'down_bytes': sum(r['down'] for r in new),
                'up_bytes': sum(r['up'] for r in new), 'server_errors': sum(r['status'] >= 500 for r in new)}
    if status == 0:
        archive = subprocess.run(['ar', 'p', str(lib), 'lib.rmeta'], capture_output=True, check=True).stdout
        plain, leaf = project['plain'], leaf_text()
        found = set(re.findall(rf'{re.escape(leaf)}2?'.encode() + (rf'|{re.escape(plain)}(?=[^-])'.encode() if plain else b''), archive))
        row |= {'version': version, 'version_ok': (version.encode() in found or not version) and not any(f != version.encode() and f.startswith((version or leaf).encode()) for f in found), 'sha256': sha256(lib)}
    with open(results / 'samples.jsonl', 'a') as f:
        f.write(json.dumps(row) + '\n')
    print(json.dumps({k: v for k, v in row.items() if k not in ('sha256', 'started')}), flush=True)
    if status or not row['version_ok'] or row.get('server_errors'):
        sys.exit(f'{label}: failed, see {results}')
    return row


def seed(name):
    """Fill a remote cache from the unedited commit and keep a copy of it."""
    snapshot = args.server / f'seed-{name}'
    if snapshot.exists():
        return
    fresh()
    remote = None if name == 'cargo-deps' else Remote('seed', results / f'seed-{name}.http', shaped=False)
    tool_name = {'cargo-deps': 'cargo-ci', 'sccache-deps': 'sccache'}.get(name, name)
    env = environment(tool_name, True)
    build(f'seed-{name}', tool_name, project['plain'], env, remote)
    if name in SCCACHE:
        run(tool('sccache'), '--stop-server', env=env, capture_output=True)
    archive = args.server / 'deps.tar.zst'
    if name in ARCHIVE:
        pack_dependencies(archive, env)
    if name == 'sccache-deps':
        upload(archive, ARCHIVE[name])
        archive.unlink()
    if remote:
        remote.stop()
        end_leftovers()
        store.rename(snapshot)
    else:
        snapshot.mkdir()
        archive.rename(snapshot / archive.name)


def pack_dependencies(archive, env):
    """Keep dependencies only, as rust-cache does."""
    members = [p['name'] for p in json.loads(capture(rust('cargo'), 'metadata', '--locked', '--no-deps', '--format-version', '1', cwd=cargo_root, env=env))['packages']]
    run(rust('cargo'), 'clean', '--locked', *[a for m in members for a in ('-p', m)], cwd=cargo_root, env=env, capture_output=True)
    # rust-cache keeps the downloaded archives and drops the unpacked sources.
    # The compression is the one GitHub's cache action uses.
    paths = [p for p in ('client/cargo/registry/index', 'client/cargo/registry/cache', 'client/cargo/git/db', cargo_root.relative_to(out) / 'target') if (out / p).exists()]
    run('tar', '--use-compress-program', 'zstd -T0 --long=30', '-cf', archive, '-C', out, *paths)


def sample(number, name, kind):
    label = f'{name}-{kind}-{number}'
    if list(results.glob(f'{label}.*')):
        sys.exit(f'{label} exists; use another round number or directory')
    fresh()
    remote = None
    if name in struos or name in SCCACHE:
        run('cp', '-a', args.server / f'seed-{name}', store)
        remote = Remote(name, results / f'{label}.http')
    elif name == 'cargo-deps':
        remote = Remote(name, results / f'{label}.http', files=args.server / 'seed-cargo-deps')
    env = environment(name, True)
    for path in (cargo_root / 'target', 'work/.struo', 'client/cargo', 'client/cache', 'client/state'):
        if (out / path).exists():
            sys.exit(f'{path} exists before {label}')
    version = edit(kind)
    build(label, name, version, env, remote)
    counted = len(remote.requests()) if remote else 0
    time.sleep(args.pause)
    version = edit_again(kind)
    build(f'{label}-next', name, version, env, remote, counted)
    if remote:
        remote.stop()
    end_leftovers()


def order(cases, number):
    """Move the starting case every two rounds and alternate the direction."""
    turn = (number - 1) // 2 % len(cases)
    turned = cases[turn:] + cases[:turn]
    return turned[::-1] if number % 2 == 0 else turned


if __name__ == '__main__':
    os.sched_setaffinity(0, cpu_set(args.cpus))
    default = ['cargo:same', 'cargo:leaf', 'cargo-ci:leaf', 'cargo-deps:leaf', 'sccache:same', 'sccache:leaf', 'sccache-deps:leaf']
    default += [f'{n}{c}' for n in struos for c in (':same', ':leaf', '-cold:leaf')]
    cases = [c.split(':') for c in (args.cases.split(',') if args.cases else default)]
    known = {'cargo', 'cargo-ci', 'cargo-deps', *SCCACHE, *struos, *(f'{n}-cold' for n in struos)}
    for name, kind in cases:
        if name not in known or kind not in ('same', 'leaf', *project['shared']):
            sys.exit(f'unknown case {name}:{kind}')
    setup()
    for name in dict.fromkeys(n for n, _ in cases):
        if name in struos or name in ('cargo-deps', *SCCACHE):
            seed(name)
    for number in range(args.first_round, args.first_round + args.rounds):
        for name, kind in order(cases, number):
            sample(number, name, kind)
    print('BENCH DONE', flush=True)
