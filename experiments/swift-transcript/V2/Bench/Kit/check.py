"""Validate a separate JS-free host against the main run's fixture records."""
from collections import Counter, defaultdict
import csv
import gzip
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from summarize import percentiles, require


def compare(reference, source):
    with gzip.open(reference, 'rt') as stream:
        expected = {}
        for row in csv.DictReader(stream):
            if row['round'] != '0':
                break
            if row['phase'] == 'named' and row['group'] in ('files', 'partial'):
                expected[row['id']] = (row['group'], row['language'], row['bytes'], row['units'])
    require(len(expected) == 135, 'Wrong reference')
    results = defaultdict(lambda: defaultdict(list))
    orders = defaultdict(Counter)
    with (gzip.open if source.suffix == '.gz' else open)(source, 'rt') as stream:
        for row in csv.DictReader(stream):
            sample = row['id']
            require(expected.get(sample) == (row['group'], row['language'], row['bytes'], row['units']),
                    'Unexpected fixture ' + sample)
            for key in ('v2', 'wasmkit'):
                record = results[sample][key]
                require(len(record) == int(row['round']), 'Wrong round')
                record.append(int(row[key + '_ns']))
            orders[sample][row['order']] += 1
    require(set(results) == set(expected), 'Incomplete set')
    rounds = len(next(iter(results.values()))['v2'])
    require(rounds > 0 and rounds % 2 == 0, 'Incomplete rounds')
    require(all(order == {'2k': rounds // 2, 'k2': rounds // 2} for order in orders.values()),
            'Unbalanced order')
    output = csv.writer(sys.stdout, lineterminator='\n')
    output.writerow(['group', 'engine', 'inputs', 'rounds', 'units', 'p50_ns', 'p95_ns', 'p99_ns',
                     'sum_p50_ns', 'sum_p95_ns', 'sum_p99_ns'])
    for group in ('files', 'partial'):
        ids = [i for i, data in expected.items() if data[0] == group]
        for engine in ('v2', 'wasmkit'):
            timings = [results[i][engine] for i in ids]
            output.writerow([group, engine, len(ids), rounds, sum(int(expected[i][-1]) for i in ids),
                             *percentiles(t for ts in timings for t in ts),
                             *percentiles(sum(row) for row in zip(*timings))])


if __name__ == '__main__':
    compare(*map(Path, sys.argv[1:]))
