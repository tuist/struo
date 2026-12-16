import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import statistics
import subprocess
import sys
import time


repo = Path('/workspace/amp/repo')
state = Path('/tmp/forge-matched-021')
work = state / 'helix'
out = Path(__file__).resolve().parent
mode = sys.argv[1]
routes = ('cargo', 'forge', 'struo-llvm', 'struo-forge')
profiles = ('dev', 'release')
scenarios = ('cold', 'no-op', 'app-edit', 'app-second', 'library-edit', 'revert')


def summarize():
    rows = json.loads((out / 'timings.json').read_text())
    summary = []
    for profile in profiles:
        for route in routes:
            for scenario in scenarios:
                selected = [r for r in rows if r['profile'] == profile and r['route'] == route and r['scenario'] == scenario]
                valid = [r['seconds'] for r in selected if r.get('validated')]
                if valid:
                    summary.append(dict(profile=profile, route=route, scenario=scenario, n=len(valid),
                                        median=statistics.median(valid), min=min(valid), max=max(valid)))
    (out / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
    for row in summary:
        print(json.dumps(row), flush=True)


if mode == 'summarize':
    summarize()
    sys.exit()
assert mode in ('smoke', 'measure')
destination = out / ('smoke' if mode == 'smoke' else 'raw')
destination.mkdir()
os.sched_setaffinity(0, set(sorted(os.sched_getaffinity(0))[:8]))
env = os.environ.copy()
for key in list(env):
    if key.startswith(('CARGO_PROFILE_', 'CARGO_BUILD_', 'CARGO_TARGET_', 'FORGE_', 'STRUO_', 'CCACHE_', 'SCCACHE_')) or key in (
        'CARGO_INCREMENTAL', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTC_WRAPPER',
        'RUSTC_WORKSPACE_WRAPPER', 'RUSTC_BOOTSTRAP', 'RUSTUP_TOOLCHAIN', 'RUSTC', 'RUSTDOC', 'CARGO_MAKEFLAGS', 'MAKEFLAGS'):
        del env[key]
sysroot = Path(subprocess.check_output(['rustc', '--print', 'sysroot'], env=env, text=True).strip())
cargo = str(sysroot / 'bin/cargo')
rustc = str(sysroot / 'bin/rustc')
forge = str(state / 'home/bin/forge')
struo = str(repo / 'target/release/struo')
plugin = state / 'home/backend/librustc_codegen_forge.so'
env.update(FORGE_HOME=str(state / 'home'), FORGE_STORE=str(state / 'store'),
           FORGE_BACKEND=str(plugin), FORGE_CARGO=cargo, FORGE_RUSTC=rustc, FORGE_OFFLINE='1',
           FORGE_MAX_MEMORY='6GiB', CARGO_NET_OFFLINE='true', RUSTC=rustc,
           STRUO_CACHE_PROVIDER='local', STRUO_CARGO_CACHE='1', STRUO_CHANGE_TRACKER='1',
           XDG_CACHE_HOME=str(state / 'cache'), XDG_CONFIG_HOME=str(state / 'config'),
           XDG_STATE_HOME=str(state / 'logs'), CCACHE_DISABLE='1', SCCACHE_DISABLE='1',
           HELIX_RUNTIME=str(work / 'runtime'), NO_COLOR='1', CARGO_TERM_COLOR='never',
           PATH=str(sysroot / 'bin') + os.pathsep + env['PATH'], RUSTUP_TOOLCHAIN='1.100.1')
for name in ('cache', 'config', 'logs'):
    (state / name).mkdir(exist_ok=True)
leaf = work / 'helix-term/src/main.rs'
library = work / 'helix-loader/src/lib.rs'
original_leaf = leaf.read_text()
original_library = library.read_text()
leaf_needle = 'println!("helix {}", VERSION_AND_GIT_HASH);'
library_needle = 'pub const VERSION_AND_GIT_HASH: &str = env!("VERSION_AND_GIT_HASH");'
assert original_leaf.count(leaf_needle) == original_library.count(library_needle) == 1


def output(command, cwd=work):
    return subprocess.check_output(command, cwd=cwd, env=env, text=True)


def sha(path):
    with open(path, 'rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def clean():
    leaf.write_text(original_leaf)
    library.write_text(original_library)
    for path in (work / 'target', work / '.struo', state / 'cache', state / 'store',
                 state / 'home/native-cache', state / 'home/cache'):
        if path.exists():
            shutil.rmtree(path)
    (state / 'cache').mkdir()
    assert not (work / 'target').exists() and not (work / '.struo').exists() and not (state / 'store').exists()


assert output(['rustc', '-vV']) == output([rustc, '-vV'])
assert output([rustc, '-vV']).startswith('rustc 1.100.1 ')
metadata = dict(utc=time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()), mode=mode,
                host=platform.uname()._asdict(), cpu_affinity=sorted(os.sched_getaffinity(0)),
                cpu=output(['lscpu']), meminfo=Path('/proc/meminfo').read_text(),
                struo_revision=output(['git', 'rev-parse', 'HEAD'], repo).strip(),
                helix_revision=output(['git', 'rev-parse', 'HEAD']).strip(),
                rustc=output([rustc, '-vV']), cargo=output([cargo, '-V']),
                forge=output([forge, '--forge-version']), forge_release=json.loads((state / 'release/manifest.json').read_text()),
                hashes={str(path): sha(path) for path in (Path(struo), Path(forge), plugin)},
                environment={key: env[key] for key in ('FORGE_HOME', 'FORGE_STORE', 'FORGE_BACKEND', 'FORGE_CARGO',
                    'FORGE_RUSTC', 'FORGE_OFFLINE', 'FORGE_MAX_MEMORY', 'CARGO_NET_OFFLINE', 'RUSTC',
                    'STRUO_CACHE_PROVIDER', 'STRUO_CARGO_CACHE', 'STRUO_CHANGE_TRACKER', 'XDG_CACHE_HOME',
                    'XDG_CONFIG_HOME', 'XDG_STATE_HOME', 'CCACHE_DISABLE', 'SCCACHE_DISABLE', 'RUSTUP_TOOLCHAIN')},
                method='Four routes; 8 CPU-affinity slots, -j8 or 8 action slots; Forge and Struo 6GiB scheduler budgets. Identical manifest profiles: dev debug=0, release opt-level=3 and lto=false. Native incremental defaults; Struo managed state enabled. Each sequence starts with empty target, .struo, isolated XDG caches, Forge store, probe cache and native cache. Dependencies/toolchains and OS page cache stay warm. No remote cache. Forge CLI defaults remain enabled, including frontend parallelism and host macros; Struo integration retains LLVM host tools and one backend thread. Timers include cache publication. Smoke traces are untimed evidence only; their cold builds disable the detached change tracker so strace can exit.')
assert metadata['helix_revision'] == '1a3fdfda6dfdda4567af6093a6249bb2bb422fc6'
assert metadata['hashes'][struo] == '2856d071b0690f814d7e3ad2d1f91f333878f9a0cc4f18d7e52a6070392f5acc'
(out / f'{mode}-metadata.json').write_text(json.dumps(metadata, indent=2) + '\n')
if mode == 'smoke':
    (out / 'setup.patch').write_text(output(['git', 'diff', '--binary']))
    (out / 'struo-source.patch').write_text(output(['git', 'diff', '--binary', '--', 'crates/struo-frontend'], repo))
    for path in ('crates/struo-frontend/prelude/rust_codegen.star', 'crates/struo-frontend/tests/rust_codegen.rs'):
        shutil.copy(repo / path, out / Path(path).name)
    shutil.copy(work / 'struo.toml', out / 'struo.toml')
    for name in ('manifest.json', 'SHA256SUMS.txt'):
        shutil.copy(state / 'release' / name, out / f'forge-{name}')

rows = []
rounds = [routes] if mode == 'smoke' else [routes, tuple(reversed(routes)), routes[2:] + routes[:2]]
try:
    for number, order in enumerate(rounds, 1):
        for profile in (profiles if number % 2 else tuple(reversed(profiles))):
            for route in order:
                clean()
                for scenario in scenarios:
                    if scenario == 'app-edit':
                        leaf.write_text(original_leaf.replace(leaf_needle, 'println!("helix-matched {}", VERSION_AND_GIT_HASH);'))
                    if scenario == 'app-second':
                        leaf.write_text(original_leaf.replace(leaf_needle, 'println!("helix-matched2 {}", VERSION_AND_GIT_HASH);'))
                    if scenario == 'library-edit':
                        library.write_text(original_library.replace(library_needle, 'pub const VERSION_AND_GIT_HASH: &str = concat!(env!("VERSION_AND_GIT_HASH"), "-matched-library");'))
                    if scenario == 'revert':
                        leaf.write_text(original_leaf)
                        library.write_text(original_library)
                    directory = destination / f'{number}-{profile}-{route}-{scenario}'
                    directory.mkdir()
                    if route.startswith('struo'):
                        command = [struo, '--cpu-limit', '8', '--memory-limit', '6GiB', '--format=json', 'build', 'cargo_helix_term_bin_hx']
                        if profile == 'release':
                            command += ['--config', 'token=release']
                        if route == 'struo-forge':
                            command += ['--config', 'token=forge']
                    else:
                        command = [cargo if route == 'cargo' else forge, 'build', '--locked', '--offline', '-j8', '-p', 'helix-term', '--bin', 'hx']
                        if profile == 'release':
                            command.append('--release')
                    (directory / 'edit.patch').write_text(output(['git', 'diff', '--binary', '--', 'helix-term/src/main.rs', 'helix-loader/src/lib.rs']))
                    before_logs = set((state / 'logs').rglob('*.log'))
                    ticks = lambda: [int(x) for x in Path('/proc/stat').read_text().splitlines()[0].split()[1:]]
                    before_ticks = ticks()
                    before_cpu = resource.getrusage(resource.RUSAGE_CHILDREN)
                    traced = mode == 'smoke' and scenario == 'cold'
                    executed = ['strace', '--seccomp-bpf', '-f', '-qq', '-s', '65535', '-e', 'trace=execve', '-o', str(directory / 'execve.log')] + command if traced else command
                    process_env = env | {'STRUO_CHANGE_TRACKER': '0'} if traced else env
                    started = time.perf_counter()
                    with (directory / 'stdout').open('w') as stdout, (directory / 'stderr').open('w') as stderr:
                        process = subprocess.run(executed, cwd=work, env=process_env, stdout=stdout, stderr=stderr)
                    elapsed = time.perf_counter() - started
                    after_cpu = resource.getrusage(resource.RUSAGE_CHILDREN)
                    delta = [b - a for a, b in zip(before_ticks, ticks())]
                    row = dict(round=number, profile=profile, route=route, scenario=scenario, command=command,
                               exit=process.returncode, seconds=elapsed, change_tracker=process_env['STRUO_CHANGE_TRACKER'],
                               child_user_seconds=after_cpu.ru_utime - before_cpu.ru_utime,
                               child_system_seconds=after_cpu.ru_stime - before_cpu.ru_stime,
                               host_cpu_jiffies=delta, host_steal_fraction=delta[7] / sum(delta[:8]) if sum(delta[:8]) else 0)
                    rows.append(row)
                    for path in set((state / 'logs').rglob('*.log')) - before_logs:
                        shutil.copy(path, directory / path.name)
                    (out / f'{mode}-timings.json').write_text(json.dumps(rows, indent=2) + '\n')
                    if mode == 'measure':
                        (out / 'timings.json').write_text(json.dumps(rows, indent=2) + '\n')
                    print(json.dumps(row), flush=True)
                    assert process.returncode == 0, str(directory)
                    artifact = work / json.loads((directory / 'stdout').read_text())['outputs'][0] if route.startswith('struo') else work / 'target' / ('release' if profile == 'release' else 'debug') / 'hx'
                    expected = ('helix-matched ' if scenario == 'app-edit' else 'helix-matched2 ' if scenario in ('app-second', 'library-edit') else 'helix ') + '25.07.1 (1a3fdfda)' + ('-matched-library' if scenario == 'library-edit' else '') + '\n'
                    actual = output([str(artifact), '--version'])
                    help_text = output([str(artifact), '--help'])
                    (directory / 'validation.json').write_text(json.dumps(dict(expected=expected, actual=actual, help='passed' if 'hx [FLAGS]' in help_text else 'failed', artifact_sha256=sha(artifact)), indent=2) + '\n')
                    assert actual == expected and 'hx [FLAGS]' in help_text, str(directory)
                    row['validated'] = True
                    (out / f'{mode}-timings.json').write_text(json.dumps(rows, indent=2) + '\n')
                    if mode == 'measure':
                        (out / 'timings.json').write_text(json.dumps(rows, indent=2) + '\n')
finally:
    leaf.write_text(original_leaf)
    library.write_text(original_library)
    if mode == 'measure':
        summarize()
