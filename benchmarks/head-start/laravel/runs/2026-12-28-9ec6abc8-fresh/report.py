import csv, json, sys
from datetime import datetime
from pathlib import Path

out = csv.writer(sys.stdout, lineterminator='\n')
out.writerow('case total_ms download_span_ms steal_pct cargo_crates cargo_archive_bytes hits misses remote_bundle_hits requests connections down_bytes up_bytes version'.split())
results = Path(sys.argv[1])
for path in sorted(results.glob('*.ms'), key=lambda p: p.stat().st_mtime_ns):
    case = path.stem
    def read(suffix):
        return path.with_suffix(suffix).read_text().splitlines()
    cpu = json.loads(read('.cpu')[0])
    assert cpu['status'] == 0
    ticks = [sum(cpu['after'][i+1][j] - cpu['before'][i+1][j] for i in cpu['cpus']) for j in range(8)]
    steal = round(100 * ticks[7] / sum(ticks), 3)
    control = case in ('seed', 'unchanged')
    version = '0.7.0' if control else '0.7.0-leaf'
    assert set(read('.version')) == {version}
    checks = read('.check')
    assert sum(s.startswith('absent ') for s in checks) == 5
    assert any(s.startswith('+pub const VERSION:') and '-leaf' in s for s in checks) == (not control)
    if case == 'unchanged':
        assert read('.sha256') == (results/'seed.sha256').read_text().splitlines()
    crates = read('.crates')
    counts = ['', '', '']
    network = ['', '', '', '']
    if case.startswith('cargo'):
        messages = read('.err')
        first = next(int(s.split()[0]) for s in messages if 'Updating crates.io index' in s)
        downloads = [int(s.split()[0]) for s in messages if ' Downloaded ' in s]
        assert len(downloads) == len(crates) > 0
        span = max(downloads) - first
    else:
        events = [json.loads(s) for s in read('.log')]
        events = [e for e in events if 'message' in e['fields']]
        fields = [e['fields'] for e in events]
        actions = [f for f in fields if f['message'] == 'completed cacheable declared graph action']
        misses = [a['identifier'] for a in actions if a['cache'] == 'miss']
        hits = sum(a['cache'] == 'hit' for a in actions)
        remote = sum(f['message'] == 'action cache hit' and f['tier'] == 'remote-bundle' for f in fields)
        counts = [hits, len(misses), remote]
        assert hits + len(misses) == len(actions) == 1196
        if case.startswith('cold') or case == 'seed':
            assert hits == remote == 0
            intervals = []
            for event in events:
                f = event['fields']
                if f['message'] == 'finished declared action phases' and f['identifier'].startswith(('fetch_response:', 'download:')):
                    end = datetime.fromisoformat(event['timestamp']).timestamp()*1000
                    intervals.append((end-f['execute_ms'], end))
            span = round(max(b for a,b in intervals) - min(a for a,b in intervals))
        else:
            assert remote and any(f['message'] == 'reused the settled graph from the remote cache' for f in fields)
            assert misses == ([] if control else ['cargo_laravel_rust:rustc'])
            requests = [json.loads(s) for s in read('.http')]
            gets = [r for r in requests if r['method'] == 'GET']
            span = round(max(r['t'] for r in gets) - min(r['t']-r['ms'] for r in gets))
            network = [len(requests), len({r['conn'] for r in requests}), sum(r['down'] for r in requests), sum(r['up'] for r in requests)]
    out.writerow([case, int(read('.ms')[0]), span, steal, len(crates), sum(int(s.split()[0]) for s in crates), *counts, *network, version])
