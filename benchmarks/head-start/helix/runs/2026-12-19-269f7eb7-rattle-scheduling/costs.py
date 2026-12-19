"""Sum executed action time per target from Struo session logs: costs.py OUT.json LOG_DIR..."""
import collections, glob, json, statistics, sys

per_run = []
for folder in sys.argv[2:]:
    costs = collections.Counter()
    for path in glob.glob(folder + '/*.log'):
        for line in open(path):
            event = json.loads(line)
            fields = event['fields']
            if fields.get('message') == 'local command finished':
                identifier = (event.get('span') or {}).get('identifier') or ''
                costs[identifier.rsplit(':', 1)[0]] += int(fields.get('duration_ms') or 0)
    per_run.append(costs)
targets = set().union(*per_run)
merged = {t: int(statistics.median([run.get(t, 0) for run in per_run])) for t in targets}
json.dump(merged, open(sys.argv[1], 'w'), indent=1, sort_keys=True)
top = sorted(merged.items(), key=lambda kv: -kv[1])[:8]
print(len(merged), 'targets; top', top)
