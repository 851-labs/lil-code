"""Validate the paired design, then report nearest-rank latencies in ns."""
import argparse
from collections import Counter, defaultdict
import csv
import gzip
from itertools import permutations
from pathlib import Path


def percentiles(sample):
    values = sorted(sample)
    return [values[(len(values) * p - 1) // 100] for p in (50, 95, 99)]


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def read(path):
    series = defaultdict(lambda: defaultdict(list))
    metadata, orders = {}, defaultdict(Counter)
    with (gzip.open if path.suffix == '.gz' else open)(path, 'rt') as source:
        for row in csv.DictReader(source):
            phase, item = row['phase'], row['id']
            key = phase, item
            info = row['group'], row['language'], int(row['bytes']), int(row['units'])
            require(metadata.setdefault(key, info) == info, f'Changed fixture {key}')
            index = int(row['round'])
            subset = phase in ('compact', 'runs')
            require(sorted(row['order']) == list('12' if subset else '12rw'), 'Wrong permutation')
            orders[key][row['order']] += 1
            for engine in ('rust', 'v1', 'v2', 'wasm'):
                value = row[engine + '_ns']
                if subset and engine in ('rust', 'wasm'):
                    require(not value, 'Extra time')
                    continue
                record = series[key][engine]
                require(value and int(value) >= 0 and len(record) == index, f'Bad timing {key}')
                record.append(int(value))

    sizes = Counter(k[0] for k in metadata)
    require(sizes == {'named': 249, 'runs': 249, 'compact': 249, 'display': 197, 'regions': 197},
            'Incomplete fixture set')
    rounds = len(next(iter(series.values()))['v2'])
    require(rounds > 0 and rounds % 24 == 0, 'Use full blocks of 24 rounds')
    four = Counter({''.join(p): rounds // 24 for p in permutations('r12w')})
    two = Counter({'12': rounds // 2, '21': rounds // 2})
    for (phase, item), order in orders.items():
        swift = phase in ('compact', 'runs')
        require(order == (two if swift else four), f'Unbalanced order for {phase} {item}')
        if phase in ('compact', 'regions'):
            counterpart = ('named' if swift else 'display', item)
            require(metadata[phase, item] == metadata[counterpart], f'Inconsistent output {item}')
        if phase == 'runs':
            require(metadata[phase, item][:3] == metadata['named', item][:3], f'Inconsistent input {item}')
    return metadata, series


def summarize(path, output):
    metadata, series = read(path)
    groups = defaultdict(list)
    for (phase, item), (group, language, _, _) in metadata.items():
        groups[phase, group, 'all'].append(item)
        groups[phase, 'all', 'all'].append(item)
        if group in ('files', 'partial'):
            groups[phase, group, language].append(item)

    with (output / 'summary.csv').open('w') as file:
        writer = csv.writer(file, lineterminator='\n')
        writer.writerow(['phase', 'group', 'language', 'engine', 'inputs', 'rounds', 'utf8_bytes',
                         'units', 'p50_ns', 'p95_ns', 'p99_ns', 'sum_p50_ns', 'sum_p95_ns',
                         'sum_p99_ns', 'v2_wins', 'v2_ties'])
        for (phase, group, language), items in sorted(groups.items()):
            values = [series[phase, item] for item in items]
            lengths = [metadata[phase, item][2] for item in items]
            units = [metadata[phase, item][3] for item in items]
            direct = [percentiles(v['v2'])[0] for v in values]
            for engine in values[0]:
                timings = [v[engine] for v in values]
                totals = [sum(t) for t in zip(*timings)]
                medians = [percentiles(ts)[0] for ts in timings]
                wins = sum(a < b for a, b in zip(direct, medians))
                ties = sum(a == b for a, b in zip(direct, medians))
                writer.writerow([phase, group, language, engine, len(items), len(totals),
                                 sum(lengths), sum(units),
                                 *percentiles(t for ts in timings for t in ts),
                                 *percentiles(totals), wins, ties])


def resources(path, output):
    groups = defaultdict(list)
    with path.open() as source:
        for row in csv.DictReader(source):
            engine = row.pop('engine')
            groups[engine].append({k: int(v) for k, v in row.items()})
    require(set(groups) == {'rust', 'v1', 'v2', 'wasm'}, 'Missing resource probe')
    spans = {(r['first_spans'], r['held_spans']) for rows in groups.values() for r in rows}
    require(len(spans) == 1, 'Unexpected output counts')
    with (output / 'resource-summary.csv').open('w') as file:
        writer = csv.writer(file, lineterminator='\n')
        writer.writerow(['engine', 'processes', 'increment_bytes', 'first_p50_ns',
                         'first_p95_ns', 'first_p99_ns', 'warm_live_bytes_p50',
                         'held_more_bytes_p50', 'held_more_blocks_p50', 'peak_rss_bytes_p50'])
        for name, rows in groups.items():
            require([r['round'] for r in rows] == list(range(24)), 'Incomplete processes')
            require(Counter(r['position'] for r in rows) == {i: 6 for i in range(4)}, 'Wrong order')
            sizes = {r['probe_bytes'] - r['host_bytes'] + r['asset_bytes'] for r in rows}
            require(len(sizes) == 1, 'Inconsistent binary sizes')

            def delta(key, stage, base):
                return percentiles(r[stage + '_' + key] - r[base + '_' + key] for r in rows)[0]

            writer.writerow([name, len(rows), sizes.pop(), *percentiles(r['setup_first_ns'] for r in rows),
                             delta('bytes', 'warm', 'before'), delta('bytes', 'held', 'warm'),
                             delta('blocks', 'held', 'warm'), percentiles(r['released_peak_rss_bytes'] for r in rows)[0]])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('timings', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--resources', type=Path)
    args = parser.parse_args()
    summarize(args.timings, args.output)
    if args.resources:
        resources(args.resources, args.output)
