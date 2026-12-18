#!/usr/bin/env python3
"""Generate Swift directly from the pinned Pierre package and Unicode data."""
from pathlib import Path
import argparse
import base64
import hashlib
import re
import tarfile
import textwrap
import urllib.request

from Generation.emit import DISABLED, render
from Generation.module import Pierre

HERE = Path(__file__).resolve().parent
INPUTS = {
    'pierre.tgz': ('https://registry.npmjs.org/@pierre/highlights/-/highlights-0.7.0.tgz',
                   'ffae26ddda9866eb03305b7a04f7cb6f0095cf52383f625cfdd124114c47a7df'),
    'DerivedCoreProperties.txt': ('https://www.unicode.org/Public/17.0.0/ucd/DerivedCoreProperties.txt',
                                  '24c7fed1195c482faaefd5c1e7eb821c5ee1fb6de07ecdbaa64b56a99da22c08'),
}
NOTICE = """// Generated from @pierre/highlights 0.7.0. Modified for native Swift.
// Copyright 2025 Pierre Computer Company. Apache-2.0. See V2/NOTICES.md.
"""


def verified(cache, name):
    path = cache / name
    url, digest = INPUTS[name]
    if path.exists():
        data = path.read_bytes()
    else:
        with urllib.request.urlopen(url, timeout=60) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f'Mismatched SHA-256 for {name}')
    if not path.exists():
        path.write_bytes(data)
    return path


def encode(data):
    return '\n'.join(textwrap.wrap(base64.b64encode(data).decode(), 112))


def identifiers(data):
    # ID_Start and ID_Continue each take one bit. Deduplicate 256-scalar pages.
    flags = bytearray(0x110000)
    for start, end, name in re.findall(
            r'^([A-F0-9]+)(?:\.\.([A-F0-9]+))?\s*; (ID_Start|ID_Continue)\s',
            data, re.M):
        bit = 1 if name == 'ID_Start' else 2
        for scalar in range(int(start, 16), int(end or start, 16) + 1):
            flags[scalar] |= bit
    assert flags[ord('a')] == 3 and flags[ord('0')] == 2
    assert not any(flags[0x40000:0xe0000]) and not any(flags[0xe0200:])
    pages, offsets = {}, bytearray()
    for n in [*range(1024), 0xe00, 0xe01]:
        page = flags[n * 256:n * 256 + 256]
        packed = bytes(sum(page[b + i] << (i * 2) for i in range(4)) for b in range(0, 256, 4))
        offsets.append(pages.setdefault(packed, len(pages)))
    return '''// Generated from Unicode 17 DerivedCoreProperties.txt.
// Copyright © 1991-2025 Unicode, Inc. See V2/NOTICES.md.
import Foundation

func identifierFlags(_ cp: Int) -> UInt8 {
    let page = cp >> 8
    guard page < 1024 || page == 0xE00 || page == 0xE01 else { return 0 }
    let index = Int(idTable[page < 1024 ? page : page - 0xE00 + 1024])
    let packed = idTable[1026 + index * 64 + ((cp & 255) >> 2)]
    return (packed >> ((cp & 3) * 2)) & 3
}

private let idTable = Array(Data(base64Encoded: """
''' + encode(offsets + b''.join(pages)) + '''
""", options: .ignoreUnknownCharacters)!)
'''


def parse_catalog(names, kinds):
    aliases = {k: int(v) for k, v in re.findall(r'^\s*"?([-+#a-z0-9]+)"?: (\d+),?$', names, re.M)}
    tokens = re.findall(r'^\s*"([.a-z_]+)",?$', kinds, re.M)
    assert len(aliases) == 447 and set(aliases.values()) == set(range(191))
    assert len(tokens) == 75 and tokens[0] == 'none'
    assert {aliases[tag] for tag in ('asciidoc', 'rst', 'marko', 'imba')} == DISABLED
    return aliases, tokens


def embedded_aliases(memory, aliases):
    # Pierre packs fence aliases by byte length. Map exactly the same six
    # tags to plain text as at the public boundary, including nested fences.
    table = memoryview(memory)[6976:6976 + 2698]
    offsets = [int.from_bytes(table[i:i + 2], 'little') for i in range(0, 40, 2)]
    assert offsets[0] == 40 and offsets[-1] == len(table)
    changed = {}
    for width, (start, stop) in enumerate(zip(offsets, offsets[1:]), 1):
        assert start <= stop and (stop - start) % width == 0
        for i in range(start, stop, width):
            if table[i] in DISABLED:
                tag = bytes(table[i + 1:i + width]).decode('ascii')
                changed[tag] = table[i]
                table[i] = 0
    assert changed == {key: i for key, i in aliases.items() if i in DISABLED}


def tables(module, names, kinds):
    aliases, tokens = parse_catalog(names, kinds)
    embedded_aliases(module.memory, aliases)
    ptr = module.globals[module.exports['inputPtr'][1]][2]
    assert ptr == 86016 and module.pages == 2
    swift = [NOTICE + 'import Foundation', f'let inputBase: Int32 = {ptr}', 'struct Globals {']
    for i, (ty, mutable, value) in enumerate(module.globals):
        storage = 'var' if mutable else 'let'
        swift.append(f'    {storage} g{i}: {ty} = {value}')
    swift.extend(['}', 'let aliases: [String: UInt8] = ['])
    swift.extend(f'    "{name}": {lang},' for name, lang in sorted(aliases.items()) if lang not in DISABLED)
    swift.extend([']', 'let tokens = ['])
    swift.extend(f'    "{name}",' for name in tokens)
    swift.extend([']', 'let initialMemory = Array(Data(base64Encoded: """',
                  encode(module.memory.rstrip(b'\x00')), '""", options: .ignoreUnknownCharacters)!)'])
    return '\n'.join(swift) + '\n'


def main():
    if not __debug__:
        raise SystemExit('Use Python without -O so all structural checks run')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('cache', type=Path, help='Scratch directory for verified developer inputs')
    parser.add_argument('--output', type=Path, default=HERE / 'Sources/SourceHighlights')
    args = parser.parse_args()
    args.cache.mkdir(parents=True, exist_ok=True)
    package = verified(args.cache, 'pierre.tgz')
    ucd = verified(args.cache, 'DerivedCoreProperties.txt').read_text(encoding='utf-8')
    with tarfile.open(package) as source:
        def read(name):
            return source.extractfile('package/dist/' + name).read()
        module = Pierre(read('highlights.wasm'))
        data = tables(module, read('languages.js').decode(), read('token-types.js').decode())
    outputs = {'Tables': data, 'UnicodeIDs': identifiers(ucd), 'Lexer': NOTICE + render(module)}
    args.output.mkdir(parents=True, exist_ok=True)
    for name, value in outputs.items():
        (args.output / (name + '.generated.swift')).write_text(value, encoding='utf-8')
    print('Generated Swift directly from Pierre 0.7.0 and Unicode 17.0.0')


if __name__ == '__main__':
    main()
