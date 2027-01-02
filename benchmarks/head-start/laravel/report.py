#!/usr/bin/env python3
"""Check every sample of a bench.py run and summarize it.

  report.py RESULTS_DIR [--csv FILE] [--json FILE] [--leave-out 1,2]

Fails if a sample is missing, failed, or did other work than its case should, if
sessions used different settings, or if the hypervisor withheld much processor time.
Differences are taken within a round, then the median of those is reported.
Only the pause before a next edit is checked for interruptions.
Rounds in which the machine was suspended between builds must be left out by
number. Their samples stay in the CSV, marked as not used.
"""
import argparse, collections, csv, datetime, json, re, statistics, sys
from pathlib import Path

ap = argparse.ArgumentParser()
ap.add_argument('results', type=Path)
ap.add_argument('--csv', type=Path)
ap.add_argument('--json', type=Path)
ap.add_argument('--most-steal', type=float, default=5)
ap.add_argument('--leave-out', type=lambda t: {int(n) for n in t.split(',')}, default=set())
args = ap.parse_args()
metas = [json.loads(l) for l in (args.results / 'meta.jsonl').read_text().splitlines()]
rows = [json.loads(l) for l in (args.results / 'samples.jsonl').read_text().splitlines()]
struos = sorted({n for m in metas for n in m['struo']}, key=len, reverse=True)
problems = []


def check(ok, label, what):
    if not ok:
        problems.append(f'{label}: {what}')


for name in struos:
    check(len({json.dumps(m['struo'][name]) for m in metas if name in m['struo']}) == 1, name, 'the binary changed during the run')
seen = collections.Counter(r['label'] for r in rows)
check(max(seen.values()) == 1, 'samples', 'a label appears twice')
started = {p.stem for p in args.results.glob('*.err')}
check(started == set(seen), 'samples', f'builds without a sample: {sorted(started - set(seen))}')

table = collections.defaultdict(dict)
expected = {}
for r in rows:
    label, name = r['label'], r['tool']
    check(r['status'] == 0 and r.get('version_ok'), label, 'failed or built the wrong version')
    check(not r.get('server_errors'), label, 'the cache server returned errors')
    if label.startswith('seed-'):
        check(not r.get('hits') and r.get('misses', 1000) > 600 and r['steal_pct'] < args.most_steal, label, 'the cache was not filled from nothing')
        r['case'] = ''
        continue
    match = re.fullmatch(r'(.+)-(same|leaf|http|core|engine)-(\d+)(-next)?', label)
    r['kind'], r['round'], r['step'] = match[2], int(match[3]), 'next edit' if match[4] else 'first build'
    r['case'] = f"{name}:{r['kind']}"
    first = not match[4]
    if name.endswith('-cold') and first:
        check(r['hits'] == 0 and r['misses'] > 1000, label, 'an uncached build reused results')
    if name in struos and first:
        right = r['misses'] == {'same': 0, 'leaf': 1}[r['kind']] if r['kind'] in ('same', 'leaf') else r['misses'] > 1
        check(right and r['hits'] > 1000 and r['down_bytes'] > 1e6, label, f"{r['hits']} hits and {r['misses']} misses")
    if name.removesuffix('-cold') in struos:
        check(r['hits'] + r['misses'] == r['actions'], label, 'actions that neither hit nor missed')
    if name in ('cargo', 'cargo-ci', 'sccache') and first:
        check(r['crates_downloaded'] > 200, label, 'crates were already downloaded')
        check(r['compiled'] > 300, label, f"only {r['compiled']} packages were built")
    if name == 'cargo-deps' and first:
        check(r['compiled'] < 40 and r['down_bytes'] > 1e8, label, f"{r['compiled']} packages were built, so the archive was not used")
    if name == 'sccache-deps' and first:
        check(r['compiled'] < 40 and r['down_bytes'] > 1e8 and r['hits'] > 0 and r['hits'] + r['misses'] < 40, label, f"{r['compiled']} packages built, {r['hits']} hits and {r['misses']} misses")
    if name == 'sccache' and first:
        check(r['hits'] > 600 and r['misses'] < 20, label, f"{r['hits']} hits and {r['misses']} misses")
    if not first:
        check(r.get('compiled', 1) == 1 and (name.startswith('sccache') or r.get('misses', 1) < 20), label, 'the next edit rebuilt more than it should')
    check(r['steal_pct'] < args.most_steal or r['round'] in args.leave_out, label, f"the hypervisor withheld {r['steal_pct']}% of processor time")
    # The same case must do the same work in every round.
    work = tuple(r.get(k) for k in ('hits', 'misses', 'compiled'))
    struo = name.removesuffix('-cold') in struos
    if struo and not first:
        work = r['misses']
    if first or struo or 'compiled' in r:
        check(expected.setdefault((r['case'], r['step']), work) == work, label, f"did {work}, other rounds {expected[r['case'], r['step']]}")
    r['used'] = r['round'] not in args.leave_out
    if r['used']:
        table[r['case'], r['step']][r['round']] = r

started_at = {r['label']: datetime.datetime.fromisoformat(r['started'].replace('Z', '+00:00')) for r in rows}
for r in rows:
    following = f"{r['label']}-next"
    if r.get('used') and following in started_at:
        waited = (started_at[following] - started_at[r['label']]).total_seconds() - r['ms'] / 1000
        check(waited < metas[0]['pause'] + 30, following, f'started {waited:.0f} s after the build before it')
rounds = sorted({r['round'] for r in rows if r.get('used')})
same = ('revision', 'cpus', 'network', 'pause', 'sccache_jobs', 'rustc', 'cpu', 'memory_kib', 'filesystem', 'server_filesystem', 'cargo', 'node', 'sccache')
check(len({json.dumps([m.get(k) for k in same] + [m['harness'][f] for f in ('bench.py', 'proxy.mjs')]) for m in metas}) == 1, 'sessions', 'ran with different settings')
planned = {(c, n) for m in metas for c in m.get('cases', []) for n in m['rounds'] if n not in args.leave_out}
for case, number in sorted(planned):
    check(all(number in table[case, step] for step in ('first build', 'next edit')), case, f'round {number} is missing')
for (case, step), samples in table.items():
    check(sorted(samples) == rounds, f'{case} {step}', f'has rounds {sorted(samples)} of {rounds}')
for kind in {case.split(':')[1] for case, _ in table}:
    check(any(f'cargo:{k}' in {c for c, _ in table} for k in (kind, 'leaf')), kind, 'has no cargo case to compare with')
if problems:
    sys.exit('\n'.join(problems))

summary = []
for (case, step), samples in table.items():
    ms = [samples[n]['ms'] for n in rounds]
    kind = case.split(':')[1]
    base = table.get((f'cargo:{kind}', step)) or table[('cargo:leaf', step)]
    saved = [base[n]['ms'] - samples[n]['ms'] for n in rounds]
    ratio = [base[n]['ms'] / samples[n]['ms'] for n in rounds]
    summary.append({'case': case, 'step': step, 'n': len(ms), 'median_ms': statistics.median(ms), 'min_ms': min(ms), 'max_ms': max(ms),
                    'saved_against_cargo_ms': statistics.median(saved), 'times_faster': round(statistics.median(ratio), 2), 'wins': sum(s > 0 for s in saved),
                    'down_mb': round(statistics.median(s.get('down_bytes', 0) for s in samples.values()) / 1e6, 1),
                    'requests': statistics.median(s.get('requests', 0) for s in samples.values()),
                    'max_steal_pct': max(s['steal_pct'] for s in samples.values())})
print('| Case | Build | Rounds | Median | Range (s) | Saved against Cargo | Times faster | Wins | Downloaded | Requests | Most steal |')
print('|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|')
for s in summary:
    print(f"| {s['case']} | {s['step']} | {s['n']} | {s['median_ms']/1000:.3f} s | {s['min_ms']/1000:.3f} to {s['max_ms']/1000:.3f} | "
          f"{s['saved_against_cargo_ms']/1000:.3f} s | {s['times_faster']:.2f} | {s['wins']}/{s['n']} | {s['down_mb']} MB | {s['requests']:g} | {s['max_steal_pct']}% |")
for r in rows:
    if r['label'].startswith('seed-'):
        print(f"\nFilling the {r['label'].removeprefix('seed-')} cache took {r['ms']/1000:.3f} s" + (f" and uploaded {r['up_bytes']/1e6:.1f} MB." if 'up_bytes' in r else '.'))
if args.json:
    args.json.write_text(json.dumps({'left_out_rounds': sorted(args.leave_out), 'most_steal_allowed_pct': args.most_steal, 'runs': metas, 'summary': summary}, indent=1) + '\n')
if args.csv:
    columns = list(dict.fromkeys(k for r in rows for k in r))
    with args.csv.open('w', newline='') as f:
        out = csv.DictWriter(f, columns, lineterminator='\n')
        out.writeheader()
        out.writerows(rows)
