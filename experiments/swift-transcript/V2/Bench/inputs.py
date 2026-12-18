"""Export the direct Wasm comparison and fixed real-file samples into scratch."""
import hashlib
import json
import subprocess
from pathlib import Path
import sys
import tarfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from prepare import verified, parse_catalog, DISABLED


REVISION = 'ebe302372298c5095ee5eee04be4422250eaa4c4'
REPO = HERE.parents[3]


def git(*args):
    return subprocess.check_output(['git', '-C', REPO, *args])


def fixtures(source):
    # Nine files per language. Use the range of nontrivial sizes in the
    # pre-experiment revision. No working tree content or private transcripts.
    by_language = {'swift': [], 'rs': [], 'py': [], 'ts': []}
    for line in git('ls-tree', '-rl', REVISION).decode().splitlines():
        metadata, path = line.split('\t', 1)
        ext = path.rsplit('.', 1)[-1]
        if ext in by_language and metadata.startswith('100'):
            size = int(metadata.split()[-1])
            if size > 0:
                by_language[ext].append((size, path))
    for ext, language in [('swift', 'swift'), ('rs', 'rust'), ('py', 'python'), ('ts', 'typescript')]:
        choices = sorted(by_language[ext])
        assert len(choices) >= 9
        for i in range(9):
            _, path = choices[(len(choices) - 1) * i // 8]
            yield language, path, git('show', REVISION + ':' + path)
    for name in ('index', 'token-types', 'langs.workerd', 'languages', 'ansi', 'tokens',
                 'theme', 'live', 'highlighter'):
        name = 'package/dist/' + name + '.js'
        yield 'javascript', name, source.extractfile(name).read()


def extract(directory):
    directory.mkdir(parents=True, exist_ok=True)
    with tarfile.open(verified(directory, 'pierre.tgz')) as source:
        def read(name):
            return source.extractfile('package/dist/' + name).read()
        aliases, tokens = parse_catalog(read('languages.js').decode(), read('token-types.js').decode())
        (directory / 'highlights.wasm').write_bytes(read('highlights.wasm'))
        catalog = {'aliases': {k: v for k, v in aliases.items() if v not in DISABLED}, 'tokens': tokens}
        (directory / 'catalog.json').write_text(json.dumps(catalog, sort_keys=True))
        files = []
        for i, (tag, path, data) in enumerate(fixtures(source)):
            files.append({'id': f'file-{tag}-{i % 9 + 1}', 'language': tag, 'path': path,
                          'size': len(data), 'sha256': hashlib.sha256(data).hexdigest(),
                          'source': data.decode('utf-8')})
        assert len(files) == 45
        (directory / 'files.json').write_text(json.dumps(files, sort_keys=True))
        for row in files:
            del row['source']
        manifest = json.dumps(files, sort_keys=True, indent=2) + '\n'
        (directory / 'manifest.json').write_text(manifest)
        print('Public file manifest SHA-256', hashlib.sha256(manifest.encode()).hexdigest())


if __name__ == '__main__':
    extract(Path(sys.argv[1]))
