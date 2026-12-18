"""Ahead-of-time lowering for Pierre's one-shot tokenization entry points."""
from dataclasses import dataclass
import re

I, L, V = 'Int32', 'Int64', 'SIMD16<UInt8>'
NATIVE = {12: 'scanIdentifier', 65: 'peek', 81: 'emit', 82: 'extend'}
DISABLED = {9, 80, 105, 143}
# Storage type and operand stack type. Extension and truncation happen at
# the instruction, so Swift can specialize each access to its natural width.
LOADS = {0x28: (I, I), 0x29: (L, L), 0x2d: ('UInt8', I), 0x2e: ('Int16', I),
         0x2f: ('UInt16', I), 0xfd00: (V, V)}
STORES = {0x36: (I, I), 0x37: (L, L), 0x3a: ('UInt8', I), 0x3b: ('UInt16', I),
          0xfd0b: (V, V)}
OPERATORS = {0x6a: '&+', 0x6b: '&-', 0x6c: '&*', 0x71: '&', 0x72: '|',
             0x73: '^', 0x74: '&<<', 0x75: '&>>'}
ZERO = {I: '0', L: '0', V: '.zero'}
TAG = {I: 'i', L: 'w', V: 'v'}


@dataclass
class Block:
    kind: int
    label: str
    prefix: tuple
    result: str
    entered: bool
    seen_else: bool = False
    exits: bool = False


class Lowering:
    """Resolve operands and all branch destinations at generation time.

    There is no dynamic stack or instruction decoding in the Swift output.
    Single-result blocks share a typed local at their join point. A branch
    transfers the last value to that location before leaving its block.
    """

    def __init__(self, module, index, guarded):
        self.module = module
        self.fn = module.functions[index]
        self.index = index
        self.types = self.fn.args + self.fn.locals
        self.stack = []
        self.blocks = []
        self.slots = {}
        self.code = []
        self.indent = 1
        self.live = True
        self.serial = 0
        self.guarded = guarded

    def line(self, text):
        self.code.append('  ' * self.indent + text)

    def slot(self, depth, kind):
        key = f's{depth}{TAG[kind]}'
        self.slots[key] = kind
        return key

    def pop(self, kind=None):
        ty = self.stack.pop()
        assert kind is None or ty == kind, (self.index, ty, kind)
        return self.slot(len(self.stack), ty)

    def push(self, kind, text):
        if kind:
            out = self.slot(len(self.stack), kind)
            self.stack.append(kind)
            self.line(f'{out} = {text}')
        else:
            self.line(text)

    def enter(self, op, result):
        test = self.pop(I) if op == 4 and self.live else None
        b = Block(op, f'b{self.serial}', tuple(self.stack), result, self.live)
        self.serial += 1
        self.blocks.append(b)
        if not b.entered or not op:
            return
        self.line(b.label + (': while true {' if op == 3 else ': do {'))
        self.indent += 1
        if op == 3:
            self.line('try tick()')
        if op == 4:
            self.line(f'if {test} != 0 {{')
            self.indent += 1

    def close(self, otherwise=False):
        b = self.blocks[-1]
        if self.live:
            assert tuple(self.stack) == b.prefix + ((b.result,) if b.result else ()), self.index
            b.exits = True
            if b.kind == 3:
                self.line('break ' + b.label)
            if not b.kind and b.result:
                self.line('return ' + self.pop(b.result))
        self.stack = list(b.prefix)
        if otherwise:
            assert b.kind == 4
            if b.entered:
                self.code.append('  ' * (self.indent - 1) + '} else {')
            self.live = b.entered
            b.seen_else = True
            return
        self.blocks.pop()
        if b.kind and b.entered:
            if b.kind == 4:
                self.indent -= 1
                self.line('}')
                if not b.seen_else:
                    assert b.result is None
                    b.exits = True
            self.indent -= 1
            self.line('}')
        self.live = b.exits
        if b.result and self.live:
            self.stack.append(b.result)

    def branch(self, depth):
        b = self.blocks[-1 - depth]
        if b.kind == 3:
            return 'continue ' + b.label
        source = ''
        if b.result:
            assert self.stack[-1] == b.result
            source = self.slot(len(self.stack) - 1, b.result)
        if not b.kind:
            return 'return' + (' ' + source if source else '')
        b.exits = True
        if source:
            target = self.slot(len(b.prefix), b.result)
            if target != source:
                self.line(f'{target} = {source}')
        return 'break ' + b.label

    def instruction(self, op, arg):
        if op in (2, 3, 4):
            self.enter(op, arg)
        elif op in (5, 11):
            self.close(op == 5)
        elif not self.live:
            return
        elif op == 0:
            self.line('throw HighlightError.invalidOutput')
            self.live = False
        elif op in (12, 15):
            self.line(self.branch(arg if op == 12 else len(self.blocks) - 1))
            self.live = False
        elif op == 13:
            self.line(f'if {self.pop(I)} != 0 {{')
            self.indent += 1
            self.line(self.branch(arg))
            self.indent -= 1
            self.line('}')
        elif op == 14:
            self.line('switch ' + self.pop(I) + ' {')
            for i, depth in enumerate(arg):
                self.line(f'case {i}:' if i + 1 < len(arg) else 'default:')
                self.indent += 1
                self.line(self.branch(depth))
                self.indent -= 1
            self.line('}')
            self.live = False
        elif op == 16:
            fn = self.module.functions[arg]
            args = ', '.join(reversed([self.pop(kind) for kind in reversed(fn.args)]))
            if arg < len(self.module.imports):
                name = self.module.imports[arg]
                text = f'{name}({args})' if arg < 2 else '0'
            else:
                text = f'try {NATIVE.get(arg, "f" + str(arg))}({args})'
            self.push(fn.result, text)
        elif op == 17:
            assert arg == (0, 0) and self.module.types[0] == ((), None)
            self.line(f'try dispatch({self.pop(I)})')
        elif op == 26:
            self.pop()
        elif op == 27:
            cond = self.pop(I)
            ty = self.stack[-1]
            b, a = self.pop(ty), self.pop(ty)
            self.push(ty, f'{cond} != 0 ? {a} : {b}')
        elif op in (32, 35):
            if op == 32:
                self.push(self.types[arg], f'v{arg}')
            else:
                self.push(self.module.globals[arg][0], f'g.g{arg}')
        elif op in (33, 34, 36):
            # Global 1 is the current input limit, including nested lexers.
            # Keep the fast lookahead bound synchronized with every write.
            if op == 36 and arg == 1:
                assert self.module.globals[arg][0] == I
                self.line(f'setEnd({self.pop(I)})')
            elif op == 36:
                self.line(f'g.g{arg} = ' + self.pop(self.module.globals[arg][0]))
            else:
                self.line(f'v{arg} = ' + self.pop(self.types[arg]))
                if op == 34:
                    self.stack.append(self.types[arg])
        elif op in (65, 66):
            self.push(I if op == 65 else L, str(arg))
        elif op in LOADS:
            word, ty = LOADS[op]
            read = f'try load({word}.self, at: {self.pop(I)}, offset: {arg})'
            self.push(ty, read if word == ty else f'{ty}({read})')
        elif op in STORES:
            word, ty = STORES[op]
            val = self.pop(ty)
            if word != ty:
                val = f'{word}(truncatingIfNeeded: {val})'
            self.line(f'try store({val}, at: {self.pop(I)}, offset: {arg})')
        elif op in (0xfc0a, 0xfc0b):
            n, src, dst = self.pop(I), self.pop(I), self.pop(I)
            if op == 0xfc0a:
                self.line(f'try moveBytes(from: {src}, to: {dst}, count: {n})')
            else:
                byte = f'UInt8(truncatingIfNeeded: {src})'
                self.line(f'try fillBytes(at: {dst}, with: {byte}, count: {n})')
        elif 0x45 <= op <= 0x5a:
            ty, code = (I, op - 0x45) if op < 0x50 else (L, op - 0x50)
            b = self.pop(ty) if code else '0'
            a = self.pop(ty)
            symbol = ('==', '==', '!=', '<', '<', '>', '>', '<=', '<=', '>=', '>=')[code]
            if code in (4, 6, 8, 10):
                a, b = f'U{ty}(bitPattern: {a})', f'U{ty}(bitPattern: {b})'
            self.push(I, f'{a} {symbol} {b} ? 1 : 0')
        elif op in (0x67, 0x68, 0x69):
            prop = ('leadingZeroBitCount', 'trailingZeroBitCount', 'nonzeroBitCount')[op - 0x67]
            self.push(I, f'Int32({self.pop(I)}.{prop})')
        elif 0x6a <= op <= 0x8a:
            ty, code = (I, op) if op < 0x7c else (L, op - 0x12)
            b, a = self.pop(ty), self.pop(ty)
            if code == 0x76:
                value = f'{ty}(bitPattern: U{ty}(bitPattern: {a}) &>> {b})'
            elif code == 0x77:
                value = f'rotateLeft({a}, {b})'
            elif code in (0x6e, 0x70):
                helper = 'checked_div' if code == 0x6e else 'checked_rem'
                value = f'try {helper}({a}, {b})'
            else:
                value = f'{a} {OPERATORS[code]} {b}'
            self.push(ty, value)
        elif op == 0xa7:
            self.push(I, f'Int32(truncatingIfNeeded: {self.pop(L)})')
        elif op == 0xad:
            self.push(L, f'Int64(UInt32(bitPattern: {self.pop(I)}))')
        elif op == 0xfd0f:
            self.push(V, f'SIMD16<UInt8>(repeating: UInt8(truncatingIfNeeded: {self.pop(I)}))')
        elif op == 0xfd53:
            self.push(I, f'{self.pop(V)} != .zero ? 1 : 0')
        elif op == 0xfd64:
            self.push(I, f'bitmask({self.pop(V)})')
        elif op >= 0xfd23:
            b, a = self.pop(V), self.pop(V)
            if op == 0xfd27:
                value = f'signedGreater({a}, {b})'
            elif op in (0xfd23, 0xfd24, 0xfd2a, 0xfd2c):
                symbol = {0xfd23: '.==', 0xfd24: '.!=', 0xfd2a: '.<=', 0xfd2c: '.>='}[op]
                value = f'laneBytes({a} {symbol} {b})'
            else:
                symbol = {0xfd4e: '&', 0xfd50: '|', 0xfd51: '^', 0xfd71: '&-'}[op]
                value = f'{a} {symbol} {b}'
            self.push(V, value)
        else:
            raise ValueError((self.index, hex(op), arg))

    def render(self):
        self.enter(0, self.fn.result)
        for op, arg in self.fn.body:
            self.instruction(op, arg)
        assert not self.blocks
        args = ', '.join(f'_ a{i}: {t}' for i, t in enumerate(self.fn.args))
        result = ' -> ' + self.fn.result if self.fn.result else ''
        header = [f'mutating func f{self.index}({args}) throws{result} {{']
        # Expose constant keyword table addresses to the Swift optimizer.
        if self.index in (16, 23, 25, 27, 57, 58):
            header.insert(0, '@inline(__always)')
        if self.guarded:
            header.extend(['  guard depth < 32 else { throw HighlightError.exhausted }',
                           '  depth += 1', '  defer { depth -= 1 }'])
        header.append('  try tick()')
        body = '\n'.join(self.code)
        used = set(re.findall(r'\bv(\d+)\b', body))
        assigned = set(re.findall(r'\bv(\d+) = ', body))
        for i, ty in enumerate(self.types):
            if str(i) not in used:
                continue
            initial = 'a' + str(i) if i < len(self.fn.args) else ZERO[ty]
            binding = 'var' if str(i) in assigned else 'let'
            header.append(f'  {binding} v{i}: {ty} = {initial}')
        for name, ty in self.slots.items():
            header.append(f'  var {name}: {ty} = {ZERO[ty]}')
        return '\n'.join(header) + '\n' + body + '\n}\n'


def render(module):
    # Built-in fence dispatch in this version reserves handles above 255
    # for plug-ins. There are none. Preserve its untyped remainder behavior.
    nested = module.functions[236].body
    assert nested[28:32] == [(65, 255), (75, None), (4, None), (2, None)]
    assert nested[112:115] == [(32, 2), (36, 0), (15, None)]
    nested[31:112] = [(65, 0), (32, 1), (32, 2), (16, 81)]
    # No external language lookup is registered, so the hook returning
    # zero always dispatches to the built-in alias resolver.
    lookup = module.functions[254].body
    assert lookup[4] == (16, 2) and lookup[11] == (16, 757)
    lookup[:] = [(32, 0), (32, 1), (16, 757), (11, None)]
    selections = [(i, n) for i, n in enumerate(module.dispatch) if i not in DISABLED]
    used, visiting, guards = set(), set(), set()

    def visit(n):
        if n in visiting:
            guards.add(n)
        if n in used or n in NATIVE or n < len(module.imports):
            return
        visiting.add(n)
        used.add(n)
        for op, arg in module.functions[n].body:
            if op == 16:
                visit(arg)
        visiting.remove(n)

    visit(15)
    for _, n in selections:
        visit(n)
    assert not used.intersection({69, 70, 80, 92, 94, 804})
    assert len(used) == 712
    swift = ['extension LexingState {', 'mutating func dispatch(_ language: Int32) throws {',
             '  guard depth < 32 else { throw HighlightError.exhausted }',
             '  depth += 1', '  defer { depth -= 1 }', '  switch language {']
    swift.extend(f'  case {i}: try f{n}()' for i, n in selections)
    swift.extend(['  default: throw HighlightError.invalidOutput', '  }', '}'])
    swift.extend(Lowering(module, n, n in guards).render() for n in sorted(used))
    return '\n'.join(swift) + '\n}\n'
