"""Compare fresh-process setup, storage and memory on macOS."""
import argparse
import csv
import itertools
import json
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / 'Footprint'))
from run import build as build_export, objects


def build(release, scratch, flag, target):
    binary = scratch / flag
    sdk = subprocess.check_output(['xcrun', '--sdk', 'macosx', '--show-sdk-path'], text=True).strip()
    cmd = ['swiftc', '-sdk', sdk, '-swift-version', '6', '-O', '-whole-module-optimization',
           '-target', target, '-D', flag, '-parse-as-library', '-module-name', 'SetupProbe',
           '-I', release, '-Xlinker', '-dead_strip', '-Xlinker', '-S', '-Xlinker', '-x']
    if (release / 'Modules').is_dir():
        cmd += ['-I', release / 'Modules']
    if flag == 'Wasm':
        cmd += [HERE / 'Sources/Compare/WasmHighlights.swift']
    elif flag != 'Host':
        cmd += objects(release, flag)
    subprocess.run([*cmd, HERE / 'Resources.swift', '-o', binary], check=True)
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('release', type=Path)
    parser.add_argument('library', type=Path)
    parser.add_argument('inputs', type=Path)
    opts = parser.parse_args()
    release = opts.release.resolve()
    assert opts.library.is_absolute() and opts.library.name == 'libRuneHighlights.dylib'
    target = json.loads(subprocess.check_output(['swiftc', '-print-target-info']))['target']
    triple = target['unversionedTriple'] + '15.0'
    with tempfile.TemporaryDirectory() as directory:
        temp = Path(directory)
        export = build_export(release, temp, 'Export', triple)
        fixtures = json.loads(subprocess.check_output([export]))
        example = next(s for s in fixtures if s['id'] == 'code-swift-reply')
        items = [s for s in fixtures if s['group'] == 'long' and 'language' in s]
        assert len(items) == 5
        payload = json.dumps([example] + items, ensure_ascii=False).encode()
        engines = {'rust': 'RuneHighlights', 'v1': 'SwiftRune', 'v2': 'SourceHighlights', 'wasm': 'Wasm'}
        host = build(release, temp, 'Host', triple).stat().st_size
        probes = {key: build(release, temp, flag, triple) for key, flag in engines.items()}
        assets = {'rust': opts.library.stat().st_size,
                  'wasm': sum((opts.inputs / file).stat().st_size for file in ('highlights.wasm', 'catalog.json'))}
        out = csv.writer(sys.stdout, lineterminator='\n')
        out.writerow(['round', 'position', 'engine', 'host_bytes', 'probe_bytes', 'asset_bytes',
                      'setup_first_ns', 'first_spans', 'held_spans',
                      *[stage + '_' + metric for stage in ('before', 'first', 'warm', 'held', 'released')
                        for metric in ('blocks', 'bytes', 'peak_rss_bytes')]])
        expected = None
        for i, order in enumerate(itertools.permutations(engines)):
            for position, key in enumerate(order):
                binary = probes[key]
                result = subprocess.check_output([binary, opts.library, opts.inputs], input=payload)
                values = list(map(int, result.strip().split(b',')))
                if expected is None:
                    expected = values[1:3]
                if len(values) != 18 or expected != values[1:3]:
                    raise SystemExit('Inconsistent probe output')
                out.writerow([i, position, key, host, binary.stat().st_size, assets.get(key, 0), *values])


if __name__ == '__main__':
    main()
