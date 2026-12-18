"""Decode only the instructions in the checksum-pinned Pierre 0.7.0 module.

This is a developer tool for one trusted input, not a general Wasm validator.
See https://webassembly.github.io/spec/core/binary/ for the binary encoding.
"""
from dataclasses import dataclass
from hashlib import sha256

WASM = '522209e3b15305ec34483a671a7b6771f3597460aff473048b64dd7377f0c4d4'
TYPES = {0x7f: 'Int32', 0x7e: 'Int64', 0x7b: 'SIMD16<UInt8>', 0x40: None}


class Reader:
    def __init__(self, data):
        self.data = data
        self.pos = 0

    def byte(self):
        self.pos += 1
        return self.data[self.pos - 1]

    def take(self, n):
        start = self.pos
        self.pos += n
        if self.pos > len(self.data):
            raise ValueError("Truncated module")
        return self.data[start:self.pos]

    def integer(self, signed=False):
        v = 0
        for shift in range(0, 70, 7):
            b = self.byte()
            v |= (b & 127) << shift
            if b < 128:
                if signed and b & 64:
                    v -= 128 << shift
                return v
        raise ValueError("Unexpected LEB128 encoding")

    def vector(self):
        return self.take(self.integer())

    def name(self):
        return self.vector().decode('utf-8')

    def expect(self, value):
        if self.byte() != value:
            raise ValueError(f"Expected {value:#x} at byte {self.pos - 1}")

    def literal(self, kind=0x7f):
        self.expect({0x7f: 0x41, 0x7e: 0x42}[kind])
        n = self.integer(signed=True)
        self.expect(0x0b)
        return n

    def done(self):
        if self.pos != len(self.data):
            raise ValueError(f"Unconsumed bytes at {self.pos}")

    def instructions(self):
        while self.pos < len(self.data):
            op = self.byte()
            if op in (0xfc, 0xfd):
                op = (op << 8) | self.integer()
            if op in (2, 3, 4):
                arg = TYPES[self.byte()]
            elif op in (0x0c, 0x0d, 0x10, 0x20, 0x21, 0x22, 0x23, 0x24):
                arg = self.integer()
            elif op == 0x0e:
                arg = tuple(self.integer() for _ in range(self.integer() + 1))
            elif op in (0x11, 0xfc0a):
                arg = self.integer(), self.integer()
            elif 0x28 <= op <= 0x3e or op in (0xfd00, 0xfd0b):
                self.integer()  # alignment hint
                arg = self.integer()
            elif op in (0x3f, 0x40, 0xfc0b):
                self.expect(0)
                arg = None
            elif op in (0x41, 0x42):
                arg = self.integer(signed=True)
            elif op == 0xfd0c:
                arg = self.take(16)
            elif op in (0, 1, 5, 0x0b, 0x0f, 0x1a, 0x1b) or 0x45 <= op <= 0xc4 or op >= 0xfd0f:
                arg = None
            else:
                raise ValueError(f"Unexpected opcode {op:#x} at {self.pos}")
            yield op, arg


@dataclass
class Function:
    args: tuple
    result: str
    locals: tuple
    body: list


class Pierre:
    def __init__(self, binary):
        if sha256(binary).hexdigest() != WASM:
            raise ValueError('Unrecognized Pierre lexers')
        stream = Reader(binary)
        if stream.take(8) != b'\x00asm\x01\x00\x00\x00':
            raise ValueError('Wrong module header')
        sections = {}
        while stream.pos < len(binary):
            kind, payload = stream.byte(), stream.vector()
            if kind:
                sections[kind] = Reader(payload)
        if sections.keys() != set(range(1, 12)) - {8}:
            raise ValueError(f"Unexpected module sections {list(sections)}")
        types = []
        sec = sections[1]
        for _ in range(sec.integer()):
            sec.expect(0x60)
            args = tuple(TYPES[b] for b in sec.vector())
            result = sec.vector()
            assert len(result) <= 1
            types.append((args, TYPES[result[0]] if result else None))
        self.types = types
        self.imports = []
        self.functions = []
        sec = sections[2]
        for _ in range(sec.integer()):
            assert sec.name() == 'env'
            self.imports.append(sec.name())
            sec.expect(0)
            self.functions.append(Function(*types[sec.integer()], (), []))
        sec = sections[3]
        definitions = [types[sec.integer()] for _ in range(sec.integer())]
        sec = sections[4]
        sec.expect(1)
        sec.expect(0x70)
        flags, count = sec.byte(), sec.integer()
        if flags:
            assert sec.integer() == count
        sec = sections[5]
        sec.expect(1)
        sec.expect(0)
        self.pages = sec.integer()
        sec = sections[6]
        self.globals = []
        for _ in range(sec.integer()):
            kind = sec.byte()
            mutable = sec.byte()
            self.globals.append((TYPES[kind], mutable, sec.literal(kind)))
        sec = sections[7]
        self.exports = {}
        for _ in range(sec.integer()):
            name, kind, index = sec.name(), sec.byte(), sec.integer()
            self.exports[name] = (kind, index)
        sec = sections[9]
        sec.expect(1)
        sec.expect(0)
        assert sec.literal() == 0 and sec.integer() == count
        self.dispatch = [sec.integer() for _ in range(count)]
        sec = sections[10]
        assert sec.integer() == len(definitions)
        for signature in definitions:
            body = Reader(sec.vector())
            extra = []
            for _ in range(body.integer()):
                n, kind = body.integer(), body.byte()
                extra.extend([TYPES[kind]] * n)
            ops = list(body.instructions())
            self.functions.append(Function(*signature, tuple(extra), ops))
        self.memory = bytearray(self.pages << 16)
        sec = sections[11]
        for _ in range(sec.integer()):
            sec.expect(0)
            address, data = sec.literal(), sec.vector()
            if address < 0 or address + len(data) > len(self.memory):
                raise ValueError("Invalid data segment")
            self.memory[address:address + len(data)] = data
        for section in sections.values():
            section.done()
