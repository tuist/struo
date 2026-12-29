"""Ordinary macOS programs: build, run, edit after a warm-up, run, compare with a fresh build of the same source."""
import json, os, re, shutil, subprocess
from mac import *
def small():
    p = LAB + '/small-source'; shutil.rmtree(p, ignore_errors=True)
    for d in ('app/src', 'lib/src', 'macros/src'): os.makedirs(f'{p}/{d}')
    f = {'Cargo.toml': '[workspace]\nmembers = ["app", "lib", "macros"]\nresolver = "2"\n',
     'app/Cargo.toml': '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\nlib = { path = "../lib" }\nmacros = { path = "../macros" }\n[build-dependencies]\n',
     'app/build.rs': 'fn main() { println!("cargo:rustc-env=BUILT=yes"); println!("cargo:rerun-if-changed=build.rs"); }\n',
     'app/src/main.rs': 'mod other;\nfn main() { println!("app-0 {} {} {} {}", lib::value(), macros::seven!(), env!("BUILT"), other::name()); if std::env::args().len() > 1 { panic!("boom"); } }\n',
     'app/src/other.rs': 'pub fn name() -> &\'static str { "other-0" }\n',
     'lib/Cargo.toml': '[package]\nname = "lib"\nversion = "0.1.0"\nedition = "2021"\n', 'lib/src/lib.rs': 'pub fn value() -> u32 { 1 }\n',
     'macros/Cargo.toml': '[package]\nname = "macros"\nversion = "0.1.0"\nedition = "2021"\n[lib]\nproc-macro = true\n',
     'macros/src/lib.rs': 'use proc_macro::TokenStream;\n#[proc_macro]\npub fn seven(_: TokenStream) -> TokenStream { "7".parse().unwrap() }\n'}
    for k, v in f.items(): open(f'{p}/{k}', 'w').write(v)
    e = env('run'); subprocess.run(['cargo', 'generate-lockfile', '--offline'], cwd=p, env=e, check=True)
    subprocess.run('git init -q; git add -A; git -c user.name=b -c user.email=b@l commit -qm x', cwd=p, shell=True, check=True); return p
def helix():
    p = B + '/helix-source'
    if not os.path.exists(p):
        subprocess.run(f'git init -q {p}; cd {p}; git fetch -q --depth=1 https://github.com/helix-editor/helix 1a3fdfda6dfdda4567af6093a6249bb2bb422fc6 && git checkout -qb bench FETCH_HEAD', shell=True, check=True)
        append(p + '/.cargo/config.toml', '\n[env]\nHELIX_DISABLE_AUTO_GRAMMAR_BUILD = "1"\n'); append(p + '/Cargo.toml', '\n[profile.dev]\ndebug = 0\n')
        subprocess.run('git add -A; git -c user.name=b -c user.email=b@l commit -qm x', cwd=p, shell=True, check=True)
    return p
def sub(p, a, b): s = open(p).read(); assert a in s, (p, a); open(p, 'w').write(s.replace(a, b))
def check(name, source, target, exe, edits, runs):
    wipe('c1'); w = clone(source, 'w1', False); cold = build('new', target, w); before = [run(f'{w}/.struo/out/{exe}', *a) for a in runs]
    h = sha(f'{w}/.struo/out/{exe}'); settled = idle(w); assert h == sha(f'{w}/.struo/out/{exe}'), 'warm-up changed the program'
    dirs = len(os.listdir(f'{w}/{STATE}/data')); res = []
    for i, (path, a, b) in enumerate(edits):
        sub(f'{w}/{path}', a, b); t = build('new', target, w); got = [run(f'{w}/.struo/out/{exe}', *x) for x in runs]; idle(w)
        wipe('c3'); f = clone(source, 'w3', False)
        for q, c, d in edits[:i + 1]: sub(f'{f}/{q}', c, d)
        tf = build('base', target, f, 'c3', CI='true'); want = [run(f'{f}/.struo/out/{exe}', *x) for x in runs]
        norm = lambda o: re.sub(r"'main' \(\d+\)", 'main', json.dumps(o).replace(w, '').replace(f, ''))
        res.append(dict(edit=path, ms=t, fresh_ms=tf, behaves_like_fresh=norm(got) == norm(want), changed=got != before, same_bytes=sha(f'{w}/.struo/out/{exe}') == sha(f'{f}/.struo/out/{exe}')))
        if norm(got) != norm(want): print(got, want)
        before = got
    sig = subprocess.run(['codesign', '-v', f'{w}/.struo/out/{exe}'], capture_output=True, text=True)
    say('programs', program=name, cold=cold, settled=settled, state_directories=dirs, signature_ok=sig.returncode == 0, output=got[0][1][:120], edits=res)
import sys
w = small()
if sys.argv[1:] == ['list']:
    p = clone(w, 'w1', False); r = subprocess.run([B + '/struo-new', 'query', 'targets'], cwd=p, env=env('c1'), capture_output=True, text=True); print(r.stdout[-3000:], r.stderr[-1500:]); raise SystemExit
check('small', w, 'cargo_app_bin_app', 'cargo_app_bin_app/app', [('app/src/main.rs', 'app-0', 'app-1'), ('app/src/other.rs', 'other-0', 'other-1'), ('lib/src/lib.rs', '{ 1 }', '{ 2 }')], [(), ('panic',)])
check('helix', helix(), 'cargo_helix_term_bin_hx', 'cargo_helix_term_bin_hx/hx', [('helix-term/src/main.rs', 'println!("helix {}", VERSION_AND_GIT_HASH)', 'println!("helix-leaf {}", VERSION_AND_GIT_HASH)'), ('helix-core/src/lib.rs', 'pub mod auto_pairs;', 'pub fn warm_edit() -> u32 { 1 }\npub mod auto_pairs;')], [('--version',), ('--health', 'rust')])
helpers('c1'); helpers('c3'); print('DONE')
