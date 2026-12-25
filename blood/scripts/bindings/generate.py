#!/usr/bin/env python3
"""Generates the typed AppKit bindings from a digest of Apple's headers.

`kit.blood` holds the raw calls on `Obj`. The other files wrap them: `Of<NSButton>` has the methods of a button
and of what a button inherits, and takes and returns objects, enums and options of their own types."""
import collections, hashlib, json, os, re, sys
digest, out = json.load(open(sys.argv[1])), sys.argv[2]
wanted = set(open(sys.argv[3]).read().split())
classes, adopts, typedefs, enums, flags = digest['classes'], digest['adopts'], digest['typedefs'], digest['enums'], set(digest['flags'])
for c in list(wanted):
    while c and not c.startswith('@'):
        wanted.add(c); c = classes.get(c)

SCALARS = {'void': '()', 'BOOL': 'bool', 'bool': 'bool', 'Boolean': 'bool', 'NSInteger': 'i64', 'NSUInteger': 'u64', 'long': 'i64', 'unsigned long': 'u64',
    'long long': 'i64', 'unsigned long long': 'u64', 'CGFloat': 'f64', 'double': 'f64', 'float': 'f32', 'int': 'i32', 'unsigned int': 'u32', 'short': 'i16',
    'unsigned short': 'u16', 'unichar': 'u16', 'uint32_t': 'u32', 'int32_t': 'i32', 'size_t': 'u64', 'CFIndex': 'i64', 'NSTimeInterval': 'f64'}
STRUCTS = {'CGPoint': 'objc.CgPoint', 'CGSize': 'objc.CgSize', 'CGRect': 'objc.CgRect', '_NSRange': 'NSRange', 'NSRange': 'NSRange', 'NSEdgeInsets': 'NSEdgeInsets',
    'NSDirectionalEdgeInsets': 'NSEdgeInsets', 'CGAffineTransform': 'CGAffineTransform', 'CATransform3D': 'CATransform3D', 'CAFrameRateRange': 'CAFrameRateRange'}
KEYWORDS = set('copy own borrow share actor async await yield do then as break catch const continue defer else enum errdefer extern fail fails false fn for from if impl in is layer let linear loop match move mut namespace needs package priv provide pub return self service struct test trait true try type view where while with dyn scope fork all race bundle dbg assert use import'.split())
ENUM_NAME = r'(NS|CA|CG|kCA|kCG|kCT|CT)'

# ---- Types

class Kind(collections.namedtuple('Kind', 'form name maybe', defaults=[False])):
    """`form` is plain, struct, enum, sel, text, object, list or class. `name` is the Blood type, or the class for the last three."""
    @property
    def is_object(k): return k.form in ('object', 'list', 'text')
    @property
    def marker(k): return f'NSArray<{k.name}>' if k.form == 'list' else 'NSString' if k.form == 'text' else 'NSMutableArray<Any>' if k.name == 'NSMutableArray' else k.name

def kind(q, depth=0):
    """What a C type becomes, or None when it has no simple form."""
    maybe = '_Nullable' in q or 'API_AVAILABLE' in q
    q = re.sub(r'\b(_Nonnull|_Nullable_result|_Nullable|_Null_unspecified|__strong|__unsafe_unretained|__weak|__kindof|const|API_AVAILABLE|API_UNAVAILABLE|API_DEPRECATED|NS_\w+|API_\w+)\b', '', q).strip()
    q = re.sub(r'\s+', ' ', q)
    if '^' in q or '(*' in q or '**' in q.replace(' ', '') or '[' in q and '<' not in q: return None
    if q in SCALARS: return Kind('plain', SCALARS[q], maybe)
    if q == 'SEL': return Kind('sel', 'objc.ObjcSel', maybe)
    if q == 'Class' or q.startswith('Class<'): return Kind('class', 'Any', maybe)
    if q == 'instancetype': return Kind('object', 'Self', maybe)
    if q == 'id': return Kind('object', 'Any', maybe)
    if q.startswith('id<'): return Kind('object', protocol_marker(q[3:-1]), maybe)
    base = re.sub(r'<.*>', '', q).strip()
    if base.endswith('*'):
        name = base[:-1].strip()
        if name in ('NSString', 'NSMutableString'): return Kind('text', 'str', maybe)
        if name == 'NSArray': return Kind('list', element(q), maybe)
        return Kind('object', name, maybe) if name in classes else None
    if q.startswith('struct '): return Kind('struct', STRUCTS[q[7:]], maybe) if q[7:] in STRUCTS else None
    if q.startswith('enum '):
        if q[5:] not in enums: return None
        return Kind('enum', q[5:], maybe) if has_type(q[5:]) else Kind('plain', width(q[5:]), maybe)
    if q in STRUCTS: return Kind('struct', STRUCTS[q], maybe)
    if re.fullmatch(r'(CG|CT|CF)\w+Ref', q): return Kind('object', q[:-3].replace('Mutable', ''), maybe)
    if q in typedefs and depth < 8:
        k = kind(typedefs[q][0], depth + 1)
        return k._replace(maybe=k.maybe or maybe) if k else None
    return None

def element(q):
    m = re.search(r'<(.*)>', q)
    k = kind(m.group(1)) if m else None
    return k.marker if k and k.form in ('object', 'text') and k.name != 'Self' else 'Any'
# Protocols whose objects have a type of their own, but whose methods are written by hand in `metal.blood`.
BY_NAME = {'MTLDevice', 'MTLTexture', 'CAMetalDrawable'}
def protocol_marker(p): return p if p in BY_NAME or '@' + p in wanted and p not in ('NSObject', 'NSAccessibilityElement') else 'Any'
def width(e): return SCALARS.get(enums[e][0] or 'unsigned int', 'u32')
def has_type(e): return bool(re.match(r'(NS|CA|CG|CT|UT)', e))

def ancestors(c):
    r = []
    while c: r.append(c); c = classes.get(c)
    return r
def conforms(c):
    """The protocols that a class or protocol takes on, with what those take on."""
    todo, r = [c] if c.startswith('@') else ancestors(c), set()
    while todo:
        for p in adopts.get(todo.pop(), []):
            if p not in r: r.add(p); todo.append(p)
    return r
parents = {p for p in classes.values() if p}

# ---- Names

def snake(s):
    s = re.sub(r'([A-Z]+)([A-Z][a-z])', r'\1_\2', s)
    return re.sub(r'([a-z0-9])([A-Z])', r'\1_\2', s).lower()
def ident(n): return n + '_' if n in KEYWORDS else n
def fname(sel): return ident('_'.join(snake(p) for p in sel.split(':') if p))
def camel(n): return ''.join(p.capitalize() for p in n.split('_'))
def short(c): return re.sub(r'^(NS|CA)', '', c)
def names(ps):
    seen, r = {'o'}, []
    for i, p in enumerate(ps):
        n = ident(snake(re.sub(r'\W', '', p[0]).strip('_'))) or f'a{i}'
        while n in seen: n += str(i)
        seen.add(n); r.append(n)
    return r

# ---- Signatures

def raw(k, param):
    """The type in `Kit`."""
    if k.is_object or k.form == 'class': t = 'Obj'
    else: t = k.name
    if t == 'Obj' or k.form == 'sel': return f'Option<{t}>' if k.maybe else t
    return ('move ' if param and k.form == 'struct' else '') + t
def concrete(k, me):
    """The type in a wrapper, in a class whose instances are `me`."""
    if k.form == 'text': return 'str'
    if k.form == 'class': t = 'ClassOf<Any>'
    elif k.is_object: t = f'Of<{me if k.name == "Self" else k.marker}>'
    else: t = k.name
    return f'Option<{t}>' if k.maybe and t[:2] in ('Of', 'Cl', 'ob') and k.form != 'struct' else t
def params(pts, ns, me):
    """Parameters and their type parameters. A required object can be of a subclass; an optional one has exactly the
    named type, since a bare `.None` couldn't say which subclass it is."""
    generics, r = [], []
    for k, n in zip(pts, ns):
        t, letter = concrete(k, me), 'XYZWVU'[len(generics)] if len(generics) < 6 else None
        if not k.maybe and letter:
            if k.form == 'class': generics.append(letter); t = f'ClassOf<{letter}>'
            elif k.form == 'object' and k.name == 'Any': generics.append(letter); t = f'Of<{letter}>'
            elif k.form == 'list' and k.name == 'Any': generics.append(letter); t = f'Of<NSArray<{letter}>>'
            elif k.form == 'object' and k.name in parents and k.name in markers: generics.append(f'{letter}: Is{k.name}'); t = f'Of<{letter}>'
        r.append(f'{n}: {t}')
    return generics, r
def result(rt, me): return '' if rt.name == '()' else f' -> {concrete(rt, me)}'
def signature(first, pts, ns, rt, me, bounds=()):
    generics, ps = params(pts, ns, me)
    generics = list(bounds) + generics
    return (f'<{", ".join(generics)}>' if generics else '') + f'({", ".join(first + ps)}){result(rt, me)}'

# Where AppKit treats an empty text as a text. An empty tooltip is still set, and VoiceOver reads an empty label
# instead of the title.
NIL_WHEN_EMPTY = {'setToolTip:', 'setToolTip:forSegment:', 'setAccessibilityLabel:', 'setAccessibilityHelp:', 'setAccessibilityDescription:', 'imageWithSystemSymbolName:accessibilityDescription:'}
def argument(sel, k, x):
    if k.form == 'text':
        if not k.maybe: return f'nsstring({x})'
        return f'text_or_nil({x})' if sel in NIL_WHEN_EMPTY else f'.Some(nsstring({x}))'
    if k.form == 'class': return f'class_or_nil({x})' if k.maybe else f'{x}.obj()'
    if k.is_object: return f'or_nil({x})' if k.maybe else f'{x}.obj()'
    return x
def answer(k, me, call):
    if k.form == 'text': return f'text_maybe({call})' if k.maybe else f'text_of({call})'
    if k.form == 'class': return f'class_maybe({call})' if k.maybe else f'class_of({call})'
    if k.is_object:
        c = me if k.name == 'Self' else k.marker
        return f'typed_maybe<{c}>({call})' if k.maybe else f'typed<{c}>({call})'
    return call

ops, used = [], {}
def op(sel, rt, pts):
    """The raw call for a selector and shape."""
    shape = (raw(rt, False), tuple(raw(p, True) for p in pts))
    if (sel, shape) not in used:
        n = used[sel, shape] = 'm_' + hashlib.sha1(repr((sel, shape)).encode()).hexdigest()[:10]
        ps = ''.join(f', {"move " if t.startswith("move ") else ""}a{i}: {t.removeprefix("move ")}' for i, t in enumerate(shape[1]))
        ops.append(f'    @objc("{sel}") priv fn {n}(o: Obj{ps})' + ('' if shape[0] == '()' else f' -> {shape[0]}'))
    return used[sel, shape]
def call(sel, rt, pts, ns, receiver, me):
    return answer(rt, me, f'Kit.{op(sel, rt, pts)}({", ".join([receiver] + [argument(sel, p, x) for p, x in zip(pts, ns)])})')

# ---- What the headers declare

SKIP = {'retain', 'release', 'autorelease', 'dealloc', 'retainCount', 'zone', 'self', 'description', 'class', 'superclass', 'copy', 'mutableCopy', 'new', 'alloc', 'finalize', 'hash', 'UTF8String', 'initialize', 'load'}
# Written by hand in `list.blood`, with the type of their elements.
BY_HAND = {'NSArray', 'NSMutableArray'}
instance, static, every = collections.OrderedDict(), collections.OrderedDict(), collections.defaultdict(list)
skipped = 0
for cls, sel, on_instance, rq, _, ps, variadic in digest['methods']:
    if variadic or sel.startswith('_'): continue
    rt, pts = kind(rq), [kind(p[1]) for p in ps]
    if rt is None or None in pts:
        skipped += cls in wanted and sel not in SKIP; continue
    method = (rt, pts, names(ps))
    if on_instance: every[sel].append((cls, *method))
    if cls not in wanted or sel in SKIP or cls in BY_HAND and sel != 'count': continue
    if sel.startswith('init') and (len(sel) == 4 or not sel[4].islower()) and on_instance:
        if not cls.startswith('@'): static.setdefault((cls, sel), (Kind('object', 'Self'), pts, names(ps), True))
    elif on_instance: instance.setdefault(sel, []).append((cls, *method))
    elif not cls.startswith('@'): static.setdefault((cls, sel), (*method, False))

real = sorted(c for c in wanted if not c.startswith('@') and c in classes)
protocols = sorted(c for c in wanted if c.startswith('@') and c != '@NSObject')
markers = set(real) | {'NSString'}
for group in list(every.values()) + [[('', r, p, n)] for r, p, n, _ in static.values()]:
    for cls, rt, pts, _ in group:
        if cls and cls not in wanted: continue
        markers |= {k.name for k in [rt, *pts] if k.form in ('object', 'list') and k.name not in ('Any', 'Self')}
for c in list(markers): markers |= set(ancestors(c)) if c in classes else set()

def trait_of(c):
    if c == '@NSObject': return 'NSObject'
    n = c.lstrip('@')
    return n + 'Protocol' if c.startswith('@') and n in classes else n
def family(c):
    """The marker classes that have the methods of a class or protocol."""
    if c == '@NSObject': c = 'NSObject'
    return {m for m in markers if m in classes and (c in conforms(m) if c.startswith('@') else c in ancestors(m))} | ({c[1:]} if c.startswith('@') else set())
families = {c: family(c) for c in {*markers, *protocols, '@NSObject'} if c in classes or c.startswith('@')}
def generic(m): return (f'<E>', f'{m}<E>') if m in BY_HAND else ('', m)

unions = {}
def bound(name, declared):
    """The trait for the classes that declare a method."""
    declared = [c for c in declared if c in families]
    tops = sorted(c for c in declared if not any(o != c and families[c] < families[o] for o in declared))
    tops = [c for i, c in enumerate(tops) if not any(families[c] == families[o] for o in tops[:i])]
    if len(tops) == 1: return 'Is' + trait_of(tops[0])
    label = 'Is' + 'Or'.join(trait_of(c) for c in tops) if len(tops) <= 3 else 'Has' + camel(name)
    return unions.setdefault(frozenset().union(*(families[c] for c in tops)), label)

# ---- Methods

methods, taken = [], {'any', 'obj', 'address', 'own', 'raw'}
for sel, group in instance.items():
    shapes = collections.OrderedDict()
    for cls, rt, pts, ns in group:
        s = shapes.setdefault((rt[:2], tuple(p[:2] for p in pts)), [[], rt, list(pts), ns])
        s[0].append(cls); s[1] = rt._replace(maybe=s[1].maybe or rt.maybe); s[2] = [a._replace(maybe=a.maybe or b.maybe) for a, b in zip(s[2], pts)]
    order = sorted(shapes.values(), key=lambda s: (-(s[0][0] in ('NSObject', 'NSView', 'NSControl')), -len(s[0])))
    for i, (declared, rt, pts, ns) in enumerate(order):
        first = snake(declared[0].lstrip('@'))
        name = fname(sel) if i == 0 else first + '_' + fname(sel)
        if name in taken: name = first + '_' + name
        if name in taken or len(name) > 100: continue
        taken.add(name)
        methods.append(f'pub fn Of.{name}{signature(["o: Of<C>"], pts, ns, rt, "C", [f"C: {bound(name, declared)}"])} needs {{ Kit }} {{ {call(sel, rt, pts, ns, "o.obj()", "C")} }}')

statics, class_ops = [], []
for c in real:
    if c in BY_HAND: class_ops.append(f'    @objc_class("{c}") priv fn c_{c}() -> Obj'); continue
    class_ops.append(f'    @objc_class("{c}") priv fn c_{c}() -> Obj')
    statics += [f'pub fn {c}.class_() -> ClassOf<{c}> needs {{ Kit }} {{ class_of(Kit.c_{c}()) }}', f'pub fn {c}.make() -> Of<{c}> needs {{ Kit }} {{ typed<{c}>(Kit.autorelease(Kit.init(Kit.alloc(Kit.c_{c}())))) }}']
    mine = {'class_', 'make'}
    for a in ancestors(c):
        for (cc, sel), (rt, pts, ns, init) in static.items():
            if cc != a or sel == 'init' or (not init and a == 'NSObject'): continue
            if a != c and init and any(x == c for (x, s2) in static if s2 == sel): continue
            name = fname(sel)
            if name in mine or len(name) > 100: continue
            mine.add(name)
            if init: body = f'typed<{c}>(Kit.autorelease(Kit.{op(sel, rt, pts)}({", ".join([f"Kit.alloc(Kit.c_{c}())"] + [argument(sel, p, x) for p, x in zip(pts, ns)])})))'
            else: body = call(sel, rt, pts, ns, f'Kit.c_{c}()', c)
            statics.append(f'pub fn {c}.{name}{signature([], pts, ns, rt, c)} needs {{ Kit }} {{ {body} }}')

# ---- Methods that classes written in Blood replace, and their parents' versions

def declaration(base, sel):
    """How a class made from `base` sees a method: its own, a protocol's of its own, or a delegate's."""
    if sel == 'dealloc': return ('NSObject', Kind('plain', '()'), [], [])
    line = ancestors(base)
    rank = lambda d: line.index(d[0]) if d[0] in line else len(line) if d[0] in conforms(base) else 99
    found = sorted((d for d in every.get(sel, []) if d[0] in line or d[0].startswith('@')), key=rank)
    # A menu action such as `copy:` goes to whichever responder has it.
    found = found or [('@', *d[1:]) for d in every.get(sel, []) if [k.name for k in d[2]] == ['Any']]
    if not found: sys.exit(f'no simple signature for {base} {sel}')
    return found[0]
services, overrides, known = [], [], {}
for line in open(sys.argv[6]).read().splitlines():
    base, sels = line.split(': ', 1)
    rows = []
    for sel in sels.split():
        cls, rt, pts, ns = declaration(base, sel)
        types = [f'Of<{base}>'] + [('move ' if p.form == 'struct' else '') + ('Of<NSString>' if p.form == 'text' and not p.maybe else 'Option<Of<NSString>>' if p.form == 'text' else concrete(p, base)) for p in pts]
        shape = lambda me: f'({", ".join([f"Of<{me}>"] + types[1:])}) -> {"Option<Of<NSString>>" if rt.form == "text" else concrete(rt, me)}'
        f = shape(base)
        rows.append(f'    @objc_block("repeatable") fn {fname(sel)}(f: {f if pts else f.replace("(", "", 1).replace(")", "", 1)}) -> objc.ObjcBlock<fn{f}>')
        if known.setdefault(sel, shape('C')) != shape('C'): sys.exit(f'{sel} has two shapes')
        if len([s for s in known if s == sel]) and not any(o[0] == sel for o in overrides):
            limit = f'C: Is{trait_of(cls)}' if cls in families and not cls.startswith('@') else 'C'
            overrides.append((sel, f'pub fn ClassDef.on_{fname(sel)}<{limit}>(mut c: ClassDef<C>, move body: objc.ObjcBlock<fn{shape("C")}>) needs {{ UI }} {{ c.replace(c"{sel}", move body) }}'))
    services.append((f'On{short(base)}', base, rows))
super_ops, supers = [], []
for sel in open(sys.argv[5]).read().split():
    cands = [d for d in every.get(sel, []) if d[0] in ('NSView', 'NSResponder', 'NSControl', 'NSObject')] or [d for d in every.get(sel, []) if d[0] in families]
    if sel == 'dealloc': cands = [('NSObject', Kind('plain', '()'), [], [])]
    if not cands: sys.exit(f'no signature for super {sel}')
    cls, rt, pts, ns = cands[0]
    ns = [n + '_' if n in ('this', 'own') else n for n in ns]
    n, limit = fname(sel), bound(fname(sel), {d[0] for d in cands})
    ps = ''.join(f', {"move " if raw(p, True).startswith("move ") else ""}a{i}: {raw(p, True).removeprefix("move ")}' for i, p in enumerate(pts)); r = raw(rt, False)
    super_ops.append(f'    @objc_super("{sel}") priv fn {n}(o: Obj, own: Obj{ps})' + ('' if r == '()' else f' -> {r}'))
    given = ', '.join(['this.obj()', 'own.obj()'] + [argument(sel, p, x) for p, x in zip(pts, ns)])
    supers.append(f'pub fn Super.{n}{signature(["this: Of<C>", "own: ClassOf<C>"], pts, ns, rt, "C", [f"C: {limit}"])} needs {{ Kit, Parent }} {{ {answer(rt, "C", f"Parent.{n}({given})")} }}')

# ---- Classes

marks = []
for m in sorted(markers):
    g, full = generic(m)
    marks.append((f'/// `{classes[m]}`\n' if classes.get(m) else '') + f'@derive(Copy) pub struct {full} {{}}')
marks += [f'@derive(Copy) pub struct {p[1:]} {{}}' for p in protocols if p[1:] not in markers]
traits = sorted((c for c in families if c != '@NSObject'), key=trait_of)
for c in traits:
    marks.append(f'pub trait Is{trait_of(c)} {{}}')
    marks += [f'impl{generic(m)[0]} Is{trait_of(c)} for {generic(m)[1]} {{}}' for m in sorted(families[c]) if m in markers or m in {p[1:] for p in protocols}]
for members, name in unions.items():
    marks.append(f'pub trait {name} {{}}')
    marks += [f'impl{generic(m)[0]} {name} for {generic(m)[1]} {{}}' for m in sorted(members)]
for c in sorted(parents & set(real) - BY_HAND):
    marks.append(f'pub fn Of.as_{snake(short(c))}<C: Is{c}>(o: Of<C>) -> Of<{c}> {{ typed<{c}>(o.obj()) }}')

# ---- Constants

consts, seen = [], set()
for e in sorted(enums):
    if not e or not has_type(e): continue
    t = width(e)
    # A transparent u64 passes for a pointer that is never null, so a call with the value 0 would stop the program.
    held, enter, leave = ('i64', '.cast_signed()', '.cast_unsigned()') if t == 'u64' else (t, '', '')
    consts.append(f'@derive(Copy, Eq, Hash) @repr(transparent) pub struct {e} {{ priv value: {held} }}\npub fn {e}.of(value: {t}) -> {e} {{ {e} {{ value: value{enter} }} }}\npub fn {e}.raw(o: {e}) -> {t} {{ o.value{leave} }}')
    if e in flags:
        consts.append(f'pub fn {e}.with(o: {e}, more: {e}) -> {e} {{ {e} {{ value: o.value | more.value }} }}\npub fn {e}.without(o: {e}, less: {e}) -> {e} {{ {e} {{ value: o.value & ~less.value }} }}\npub fn {e}.shared(o: {e}, b: {e}) -> {e} {{ {e} {{ value: o.value & b.value }} }}\npub fn {e}.overlaps(o: {e}, b: {e}) -> bool {{ o.value & b.value != 0 }}\npub fn {e}.has(o: {e}, all: {e}) -> bool {{ o.value & all.value == all.value }}')
for e, row in enums.items():
    for v in row[1]:
        n, val = v[0], v[1]
        if not re.match(ENUM_NAME, n) or n in seen: continue
        k = (kind(v[2]) or Kind('plain', 'i64')) if len(v) > 2 else Kind('enum', e) if e and has_type(e) else Kind('plain', SCALARS.get(row[0] or 'NSInteger', 'i64'))
        ty = width(k.name) if k.form == 'enum' else k.name
        if ty[0] not in 'iu' or val < 0 and ty[0] == 'u' or val >= 2**(int(ty[1:]) - (ty[0] == 'i')): continue
        seen.add(n); consts.append(f'pub const {n}: {k.name} = ' + (f'{k.name} {{ value: {val - 2**64 if ty == "u64" and val >= 2**63 else val} }}' if k.form == 'enum' else str(val)))
data, data_ops = [], []
for n, q in digest['consts']:
    if not re.match(r'(NS|kCA|kCT|UT|CA)', n) or n in seen: continue
    k = kind(q)
    if not k or not (k.form in ('text', 'object') or k.name == 'f64'): continue
    if k.form == 'object' and k.name not in markers | {'Any'}: continue
    seen.add(n); t = 'f64' if k.name == 'f64' else 'Obj'
    data_ops.append(f'    @c_symbol("{n}") priv fn d_{n}() -> std.ffi.Ptr<{t}>')
    data.append(f'pub fn {n}() -> {concrete(k._replace(maybe=False), "Any")} needs {{ Kit, std.Unsafe }} {{ {answer(k._replace(maybe=False), "Any", f"Kit.d_{n}().read()")} }}')

# ---- Files

head = '// Generated by scripts/bindings.sh from the macOS SDK. Do not edit.\nnamespace mac\n\n'
def write(name, *parts): open(f'{out}/{name}.blood', 'w').write(head + '\n'.join(p if isinstance(p, str) else '\n'.join(p) for p in parts) + '\n')
os.makedirs(out, exist_ok=True)
write('kit', '/// The raw calls, private to this package.\npub extern service Kit {', open(sys.argv[4]).read().rstrip('\n'), class_ops, ops, data_ops, '}\npub extern service Parent {', super_ops, '}')
write('classes', marks)
write('statics', statics)
write('objects', methods)
write('constants', consts, data)
write('overrides', '/// Every way to make a method. Generated from `scripts/bindings/overrides.txt`.', f'pub bundle Bodies = {{ {", ".join(s[0] for s in services)} }}',
    [f'/// Methods for a class made from `{base}`.\npub extern service {n} {{\n' + '\n'.join(rows) + '\n}' for n, base, rows in services], [o[1] for o in overrides],
    '\n/// Calls the parent class. `own` is the class whose method is running, from `ClassDef.own`.\n@derive(Copy) pub struct Super {}', supers)
print(len(ops), 'calls', len(methods), 'methods', len(statics), 'class methods', len(markers), 'classes', len(unions), 'shared traits', len(consts), 'constants', skipped, 'skipped')
