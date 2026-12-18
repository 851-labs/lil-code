"""Translate the finite expression vocabulary of Rune's generated lexers.

Accept only recognized patterns. Operands in this IR are simple stack slots,
so Swift's eager evaluation and precedence require no extra temporaries.
"""

import re


def expr(s):
    if re.fullmatch(r'(?:s\d+[ilv]|[al]\d+)', s):
        return s
    if re.fullmatch(r'm\.g\d+', s):
        return 'g.' + s[2:]
    if re.fullmatch(r'-?\d+i(?:32|64)', s):
        return s[:-3]
    if re.fullmatch(r'm\.ld\w+\(s\d+i, \d+\)', s):
        return 'try ' + s[2:]
    if re.fullmatch(r'm\.grow\(s\d+i\)', s):
        return s[2:]
    if s == '(m.mem.len() / PAGE) as i32':
        return 'memPages'
    if re.fullmatch(r'f\d+\(m(?:, s\d+[ilv])*\)', s):
        return 'try ' + re.sub(r'\(m(?:, )?', '(', s)
    if s.startswith('env::'):
        # env.rs returns zero for all custom-lexer hooks in the native build.
        if s.startswith(('env::fence_language(', 'env::fence_lex(', 'env::lex_line(')):
            return '0'
        if s.startswith(('env::is_id_start(', 'env::is_id_continue(')):
            return s[5:].replace('&mut m.mem, ', '')
    if re.fullmatch(r's\d+[il] [|^&] s\d+[il]', s):
        return s
    m = re.fullmatch(r'if (s\d+i) != 0 \{ (s\d+[ilv]) \} else \{ (s\d+[ilv]) \}', s)
    if m:
        return m.expand(r'\1 != 0 ? \2 : \3')
    m = re.fullmatch(r'\((s\d+[il]) ([!<>=]=|[<>]) (s\d+[il]|0)\) as i32', s)
    if m:
        return m.expand(r'\1 \2 \3 ? 1 : 0')
    m = re.fullmatch(r'\(\((s\d+[il]) as u(32|64)\) ([<>]=?) \((s\d+[il]) as u\2\)\) as i32', s)
    if m:
        return m.expand(r'UInt\2(bitPattern: \1) \3 UInt\2(bitPattern: \4) ? 1 : 0')
    m = re.fullmatch(r'(s\d+[il])\.wrapping_(add|sub|mul|shl|shr)\((s\d+[il])(?: as u32)?\)', s)
    if m:
        op = {'add': '&+', 'sub': '&-', 'mul': '&*', 'shl': '&<<', 'shr': '&>>'}[m[2]]
        return f'{m[1]} {op} {m[3]}'
    m = re.fullmatch(r'\((s\d+[il]) as u(32|64)\)\.(wrapping_shr|rotate_left|checked_div|checked_rem)\((s\d+[il]) as u32\)(?:\.unwrap_or_else\(\|\| trap\(\)\))? as i\2', s)
    if m:
        a, width, op, b = m.groups()
        if op == 'wrapping_shr':
            return f'Int{width}(bitPattern: UInt{width}(bitPattern: {a}) &>> {b})'
        if op == 'rotate_left':
            return f'rotateLeft({a}, {b})'
        return f'try {op}({a}, {b})'
    m = re.fullmatch(r'(s\d+i)\.(leading_zeros|trailing_zeros|count_ones)\(\) as i32', s)
    if m:
        prop = {'leading_zeros': 'leadingZeroBitCount', 'trailing_zeros': 'trailingZeroBitCount',
                'count_ones': 'nonzeroBitCount'}[m[2]]
        return f'Int32({m[1]}.{prop})'
    m = re.fullmatch(r'(s\d+i) as u32 as i64', s)
    if m:
        return m.expand(r'Int64(UInt32(bitPattern: \1))')
    m = re.fullmatch(r'(s\d+l) as i32', s)
    if m:
        return m.expand(r'Int32(truncatingIfNeeded: \1)')
    if s == '[0u8; 16]':
        return 'SIMD16<UInt8>.zero'
    m = re.fullmatch(r'\[(s\d+i) as u8; 16\]', s)
    if m:
        return m.expand(r'SIMD16<UInt8>(repeating: UInt8(truncatingIfNeeded: \1))')
    m = re.fullmatch(r'\((s\d+v) != \[0u8; 16\]\) as i32', s)
    if m:
        return m.expand(r'\1 != .zero ? 1 : 0')
    m = re.fullmatch(r'lanes\((s\d+v), (s\d+v), \|x, y\| x ([!=<>]=) y\)', s)
    if m:
        return m.expand(r'laneBytes(\1 .\3 \2)')
    m = re.fullmatch(r'lanes\((s\d+v), (s\d+v), \|x, y\| x as i8 > y as i8\)', s)
    if m:
        return m.expand(r'signedGreater(\1, \2)')
    m = re.fullmatch(r'map2\((s\d+v), (s\d+v), (?:\|x, y\| x ([|^&]) y|u8::wrapping_sub)\)', s)
    if m:
        return f'{m[1]} {m[3] or "&-"} {m[2]}'
    if re.fullmatch(r'bitmask\(s\d+v\)', s):
        return s
    raise ValueError(f'Unknown lexer expression: {s}')
