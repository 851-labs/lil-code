"""Prepare a separate WasmKit process without changing any Swift package."""
import hashlib
from pathlib import Path
import shutil
import sys
import tarfile
import urllib.request

HERE = Path(__file__).resolve().parent
REV = 'b6272c1b4ce19c32adefa6ea2a487665d7d1d000'
SHA256 = 'a10698ba7cae10c6a83dee1c18773819c623b3f32e8dc0094b13015a4bf7772d'
SOURCE = 'https://codeload.github.com/swiftwasm/WasmKit/tar.gz/' + REV


def prepare(scratch):
    scratch.mkdir(exist_ok=True, parents=True)
    archive = scratch / 'kit.tgz'
    if not archive.exists():
        with urllib.request.urlopen(SOURCE, timeout=90) as response:
            archive.write_bytes(response.read())
    if hashlib.sha256(archive.read_bytes()).hexdigest() != SHA256:
        raise SystemExit('WasmKit 0.5.1 archive checksum mismatch')
    package = scratch / 'package'
    if package.exists():
        raise SystemExit('Use a new scratch directory for the Kit probe')
    package.mkdir()
    with tarfile.open(archive) as source:
        for file in source:
            if not file.isfile():
                continue
            name = Path(file.name).relative_to('WasmKit-' + REV)
            if '..' in name.parts or name.is_absolute():
                raise SystemExit('Unexpected archive member')
            if str(name) != 'LICENSE' and not any(
                name.parts[:2] == ('Sources', module)
                for module in ('WasmTypes', 'WasmParser', '_CWasmKit', 'WasmKit')
            ):
                continue
            dest = package / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(source.extractfile(file).read())
    shutil.copyfile(HERE / 'Package.swift.in', package / 'Package.swift')
    for target, folder in [('Probe', HERE), ('SourceHighlights', HERE.parents[1] / 'Sources/SourceHighlights')]:
        where = package / 'Sources' / target
        where.mkdir()
        for file in folder.glob('*.swift'):
            shutil.copyfile(file, where / file.name)
    if not (package / 'Sources/SourceHighlights/Lexer.generated.swift').is_file():
        raise SystemExit('Run V2/prepare.py first')


if __name__ == '__main__':
    prepare(Path(sys.argv[1]))
