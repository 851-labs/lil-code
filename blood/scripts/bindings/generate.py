#!/usr/bin/env python3
"""Generates the AppKit bindings from a digest of Apple's headers."""
import collections, hashlib, json, os, re, sys
digest, out = json.load(open(sys.argv[1])), sys.argv[2]
wanted = set(open(sys.argv[3]).read().split())
classes, typedefs, enums = digest['classes'], digest['typedefs'], digest['enums']
for c in list(wanted):
    while c and not c.startswith('@'):
        wanted.add(c); c = classes.get(c)

SCALARS = {'void': '()', 'BOOL': 'bool', 'bool': 'bool', 'Boolean': 'bool', 'NSInteger': 'i64', 'NSUInteger': 'u64', 'long': 'i64', 'unsigned long': 'u64',
    'long long': 'i64', 'unsigned long long': 'u64', 'CGFloat': 'f64', 'double': 'f64', 'float': 'f32', 'int': 'i32', 'unsigned int': 'u32', 'short': 'i16',
    'unsigned short': 'u16', 'unichar': 'u16', 'uint32_t': 'u32', 'int32_t': 'i32', 'size_t': 'u64', 'CFIndex': 'i64', 'NSTimeInterval': 'f64', 'SEL': 'objc.ObjcSel'}
STRUCTS = {'CGPoint': 'objc.CgPoint', 'CGSize': 'objc.CgSize', 'CGRect': 'objc.CgRect', '_NSRange': 'NSRange', 'NSRange': 'NSRange', 'NSEdgeInsets': 'NSEdgeInsets',
    'NSDirectionalEdgeInsets': 'NSEdgeInsets', 'CGAffineTransform': 'CGAffineTransform', 'CATransform3D': 'CATransform3D', 'CAFrameRateRange': 'CAFrameRateRange'}
KEYWORDS = set('copy own borrow share actor async await yield do then as break catch const continue defer else enum errdefer extern fail fails false fn for from if impl in is layer let linear loop match move mut namespace needs package priv provide pub return self service struct test trait true try type view where while with dyn scope fork all race bundle dbg assert use import'.split())

def kind(q, d, depth=0):
    """(blood type, nullable) for a C type, or None when it has no simple form."""
    nullable = '_Nullable' in q or 'API_AVAILABLE' in q
    q = re.sub(r'\b(_Nonnull|_Nullable_result|_Nullable|_Null_unspecified|__strong|__unsafe_unretained|__weak|__kindof|const|API_AVAILABLE|API_UNAVAILABLE|API_DEPRECATED|NS_\w+|API_\w+)\b', '', q).strip()
    q = re.sub(r'\s+', ' ', q)
    if '^' in q or '(*' in q or '**' in q.replace(' ', '') or '[' in q and '<' not in q: return None
    if q in SCALARS: return SCALARS[q], nullable
    if q in ('id', 'instancetype', 'Class') or q.startswith('id<'): return 'Obj', nullable
    base = re.sub(r'<.*>', '', q).strip()
    if base.endswith('*'):
        name = base[:-1].strip()
        if name in ('NSString', 'NSMutableString'): return 'str', nullable
        if name in classes: return 'Obj', nullable
        return None
    if q.startswith('struct '): return (STRUCTS[q[7:]], nullable) if q[7:] in STRUCTS else None
    if q.startswith('enum '):
        e = enums.get(q[5:])
        t = SCALARS.get(e[0] or 'unsigned int') if e else None
        return (t, nullable) if t else None
    if q in STRUCTS: return STRUCTS[q], nullable
    if re.fullmatch(r'(CG|CT|CF)\w+Ref', q): return 'Obj', nullable
    if q in typedefs and depth < 8:
        k = kind(typedefs[q][0], None, depth + 1)
        return (k[0], k[1] or nullable) if k else None
    return None

def snake(s):
    s = re.sub(r'([A-Z]+)([A-Z][a-z])', r'\1_\2', s)
    return re.sub(r'([a-z0-9])([A-Z])', r'\1_\2', s).lower()
def fname(sel): return ident('_'.join(snake(p) for p in sel.split(':') if p))
def ident(n): return n + '_' if n in KEYWORDS else n
def names(ps):
    seen, r = {'o'}, []
    for i, p in enumerate(ps):
        n = ident(snake(re.sub(r'\W', '', p[0]).strip('_'))) or f'a{i}'
        while n in seen: n += str(i)
        seen.add(n); r.append(n)
    return r

SKIP = {'retain', 'release', 'autorelease', 'dealloc', 'retainCount', 'zone', 'self', 'description', 'class', 'superclass', 'copy', 'mutableCopy', 'new', 'alloc', 'finalize', 'hash', 'UTF8String', 'initialize', 'load'}
inst, stat = collections.OrderedDict(), collections.OrderedDict()
skipped = 0
for cls, sel, instance, rq, rd, ps, variadic in digest['methods']:
    if cls not in wanted or sel in SKIP or variadic or sel.startswith('_'): continue
    rt, pts = kind(rq, rd), [kind(p[1], p[2]) for p in ps]
    if rt is None or None in pts: skipped += 1; continue
    if sel.startswith('init') and (len(sel) == 4 or not sel[4].islower()) and instance:
        if not cls.startswith('@'): stat.setdefault((cls, sel), (rt, pts, names(ps), True))
    elif instance: inst.setdefault(sel, []).append((cls, rt, pts, names(ps)))
    elif not cls.startswith('@'): stat.setdefault((cls, sel), (rt, pts, names(ps), False))

ops, wraps, used = [], [], {}
def raw(k, param):
    t = 'Obj' if k[0] == 'str' else k[0]
    if t == 'objc.ObjcSel': return '', f'Option<{t}>' if k[1] else t
    if t != 'Obj' : return ('move ' if param and ('.' in t and t != 'objc.ObjcSel' or t in STRUCTS.values()) else '', t)
    return '', 'Option<Obj>' if k[1] else 'Obj'
def nice(k):
    if k[0] in ('objc.ObjcSel', 'Obj'): return f'Option<{k[0]}>' if k[1] else k[0]
    return k[0]
def op(sel, rt, pts, key):
    if key in used: return used[key]
    n = 'm_' + hashlib.sha1(repr(key).encode()).hexdigest()[:10]; used[key] = n
    ps = ''.join(', %sa%d: %s' % (raw(p, True)[0], i, raw(p, True)[1]) for i, p in enumerate(pts))
    r = raw(rt, False)[1]
    ops.append(f'    @objc("{sel}") fn {n}(o: Obj{ps})' + ('' if r == '()' else f' -> {r}'))
    return n
# Where AppKit treats an empty text as a text. An empty tooltip is still set, and VoiceOver reads an empty label
# instead of the title.
NIL_WHEN_EMPTY = {'setToolTip:', 'setToolTip:forSegment:', 'setAccessibilityLabel:', 'setAccessibilityHelp:', 'setAccessibilityDescription:', 'imageWithSystemSymbolName:accessibilityDescription:'}
def text_argument(sel, nullable, x):
    if sel in NIL_WHEN_EMPTY and nullable: return f'ns_maybe({x})'
    return f'.Some(ns({x}))' if nullable else f'ns({x})'
def call(sel, n, recv, rt, pts, ns):
    a = ''.join(', ' + (text_argument(sel, p[1], x) if p[0] == 'str' else x) for p, x in zip(pts, ns))
    c = f'Kit.{n}({recv}{a})'
    return f'text({c})' if rt == ('str', False) else f'text_maybe({c})' if rt == ('str', True) else c
def sig(pts, ns): return ', '.join(f'{x}: {nice(p)}' for p, x in zip(pts, ns))
def ret(rt): return '' if rt[0] == '()' else f' -> {nice(rt)}'

taken = set()
for sel, group in inst.items():
    shapes = collections.OrderedDict()
    for cls, rt, pts, ns in group:
        key = (rt[0], tuple(p[0] for p in pts))
        s = shapes.setdefault(key, [[], rt, list(pts), ns])
        s[0].append(cls); s[1] = (rt[0], s[1][1] or rt[1]); s[2] = [(a[0], a[1] or b[1]) for a, b in zip(s[2], pts)]
    order = sorted(shapes.values(), key=lambda s: (-(s[0][0] in ('NSObject', 'NSView', 'NSControl')), -len(s[0])))
    for i, (clss, rt, pts, ns) in enumerate(order):
        name = fname(sel) if i == 0 else snake(clss[0].lstrip('@')) + '_' + fname(sel)
        if name in taken: name = snake(clss[0].lstrip('@')) + '_' + name
        if name in taken or len(name) > 100: continue
        taken.add(name)
        n = op(sel, rt, pts, (sel, rt, tuple(pts)))
        wraps.append(f'pub fn Obj.{name}(o: Obj{", " if pts else ""}{sig(pts, ns)}){ret(rt)} needs {{ Kit }} {{ {call(sel, n, "o", rt, pts, ns)} }}')
cls_ops, done = [], set()
real = sorted(c for c in wanted if not c.startswith('@') and c in classes)
for c in real:
    cls_ops.append(f'    @objc_class("{c}") fn c_{c}() -> Obj')
    wraps += [f'/// `{c}` : `{classes[c]}`', f'pub struct {c} {{}}', f'pub fn {c}.class_() -> Obj needs {{ Kit }} {{ Kit.c_{c}() }}', f'pub fn {c}.make() -> Obj needs {{ Kit }} {{ Kit.autorelease(Kit.init(Kit.alloc(Kit.c_{c}()))) }}']
    chain, a = [], c
    while a: chain.append(a); a = classes.get(a)
    mine = {'class_', 'make'}
    for a in chain:
        for (cc, sel), (rt, pts, ns, init) in stat.items():
            if cc != a or sel == 'init' or (not init and a in ('NSObject',)): continue
            if a != c and init and any(x == c for (x, s2) in stat if s2 == sel): continue
            name = fname(sel)
            if name in mine or len(name) > 100: continue
            mine.add(name)
            if init: n = op(sel, ('Obj', False), pts, (sel, ('Obj', False), tuple(pts))); body = 'Kit.autorelease(%s)' % call(sel, n, f'Kit.alloc(Kit.c_{c}())', ('Obj', False), pts, ns); rt = ('Obj', False)
            else: n = op(sel, rt, pts, (sel, rt, tuple(pts))); body = call(sel, n, f'Kit.c_{c}()', rt, pts, ns)
            wraps.append(f'pub fn {c}.{name}({sig(pts, ns)}){ret(rt)} needs {{ Kit }} {{ {body} }}')
consts, seen = [], set()
for e, row in enums.items():
    t = SCALARS.get(row[0] or 'NSInteger', 'i64')
    for v in row[1]:
        n, val = v[0], v[1]
        if not re.match(r'(NS|CA|CG|kCA|kCG|kCT|CT)', n) or n in seen: continue
        ty = t
        if len(v) > 2: k = kind(v[2], None); ty = k[0] if k else 'i64'
        if ty[0] not in 'iu' or val < 0 and ty[0] == 'u' or val >= 2**(int(ty[1:]) - (ty[0] == 'i')): continue
        seen.add(n); consts.append(f'pub const {n}: {ty} = {val}')
data = []
for n, q in digest['consts']:
    if not re.match(r'(NS|kCA|kCT|UT|CA)', n) or n in seen: continue
    k = kind(q, None)
    if not k or k[0] not in ('str', 'Obj', 'f64'): continue
    seen.add(n); t = 'f64' if k[0] == 'f64' else 'Obj'
    ops.append(f'    @c_symbol("{n}") fn d_{n}() -> std.ffi.Ptr<{t}>')
    data.append(f'pub fn {n}() -> str needs {{ Kit, std.Unsafe }} {{ text(Kit.d_{n}().read()) }}' if k[0] == 'str'
        else f'pub fn {n}() -> {t} needs {{ Kit, std.Unsafe }} {{ Kit.d_{n}().read() }}')
supers = []
for sel in open(sys.argv[5]).read().split():
    cands = [g for g in inst.get(sel, []) if g[0] in ('NSView', 'NSResponder', 'NSControl', 'NSObject')] or inst.get(sel, [])
    if sel == 'dealloc': rt, pts = ('()', False), []
    elif cands: _, rt, pts, _n = cands[0]
    else: print('no signature for super', sel); continue
    ps = ''.join(', %sa%d: %s' % (raw(p, True)[0], i, raw(p, True)[1]) for i, p in enumerate(pts)); r = raw(rt, False)[1]
    supers.append(f'    @objc_super("{sel}") fn {fname(sel)}(o: Obj, own: Obj{ps})' + ('' if r == '()' else f' -> {r}'))
head = '// Generated by scripts/bindings.sh from the macOS SDK. Do not edit.\nnamespace mac\n\n'
os.makedirs(out, exist_ok=True)
hand = open(sys.argv[4]).read()
open(f'{out}/kit.blood', 'w').write(head + 'pub extern service Kit {\n' + hand + '\n'.join(cls_ops + ops) + '\n}\n\n/// Calls the parent class. `own` is the class whose method is running, from `ClassDef.own`.\npub extern service Super {\n' + '\n'.join(supers) + '\n}\n')
open(f'{out}/objects.blood', 'w').write(head + '\n'.join(wraps) + '\n')
open(f'{out}/constants.blood', 'w').write(head + '\n'.join(consts + data) + '\n')
print(len(ops), 'ops', len(wraps), 'wrappers', len(consts), 'constants', len(data), 'data', skipped, 'skipped')
