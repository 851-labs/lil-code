"""Reduces clang's AST dump to the methods, enums and constants the generator reads."""
import json, sys
root=json.load(open(sys.argv[1]))
classes={};adopts={};flags=[];methods=[];typedefs={};enums={};consts=[];funcs=[]
def params(n): return [(p.get('name',''),p['type']['qualType'],p['type'].get('desugaredQualType')) for p in n.get('inner',[]) if p['kind']=='ParmVarDecl']
def cval(n):
    for c in n.get('inner',[]):
        if 'value' in c and c['kind'] in('ConstantExpr','IntegerLiteral') and str(c['value']).lstrip('-').isdigit(): return c['value']
        v=cval(c)
        if v is not None: return v
for n in root['inner']:
    k=n['kind']
    if k in('ObjCInterfaceDecl','ObjCCategoryDecl','ObjCProtocolDecl'):
        if k=='ObjCInterfaceDecl':
            cls=n['name']
            if n.get('super',{}).get('name'): classes[cls]=n['super'].get('name')
            else: classes.setdefault(cls,None)
        elif k=='ObjCCategoryDecl': cls=n['interface']['name']
        else: cls='@'+n['name']
        for p in n.get('protocols',[]): adopts.setdefault(cls,{})['@'+p['name']]=1
        for m in n.get('inner',[]):
            if m['kind']=='ObjCMethodDecl':
                methods.append([cls,m['name'],bool(m.get('instance')),m['returnType']['qualType'],m['returnType'].get('desugaredQualType'),params(m),bool(m.get('variadic'))])
    elif k=='TypedefDecl': typedefs[n['name']]=[n['type']['qualType'],n['type'].get('desugaredQualType')]
    elif k=='EnumDecl':
        prev=-1;vals=[]
        if any(c['kind']=='FlagEnumAttr' for c in n.get('inner',[])): flags.append(n.get('name',''))
        for c in n.get('inner',[]):
            if c['kind']!='EnumConstantDecl': continue
            v=cval(c); v=prev+1 if v is None else int(v); prev=v; vals.append([c['name'],v])
        enums.setdefault(n.get('name',''),[n.get('fixedUnderlyingType',{}).get('qualType'),[]])[1].extend(vals)
    elif k=='VarDecl' and n.get('storageClass')=='extern': consts.append([n['name'],n['type']['qualType']])
    elif k=='VarDecl' and n.get('storageClass')=='static' and n['name'][:2] in('NS','CA','CG','UT'):
        v=cval(n)
        if v is not None: enums.setdefault('@static',['NSInteger',[]])[1].append([n['name'],int(v),n['type']['qualType']])
    elif k=='FunctionDecl' and n['name'][:2] in('CG','CT','CA','NS','CF'): funcs.append([n['name'],n['type']['qualType'],params(n)])
json.dump(dict(classes=classes,adopts={k:list(v) for k,v in adopts.items()},flags=sorted(set(flags)),methods=methods,typedefs=typedefs,enums=enums,consts=consts,funcs=funcs),open(sys.argv[2], 'w'))
print(len(classes),len(methods),len(typedefs),len(enums),len(consts),len(funcs))
