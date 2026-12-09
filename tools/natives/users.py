# natives_using(ea, depth): native handlers that reach function ea within depth calls.
import ida_funcs, idautils, os
import os as _os, tempfile as _tempfile
# Where the work files are: NATIVES_SCRATCH, else a folder in the temp directory.
SCR = _os.environ.get("NATIVES_SCRATCH", _os.path.join(_tempfile.gettempdir(), "natives"))
H = {}
SIG = {}
for line in open(os.path.join(SCR, "natives-sigs.tsv")):
    h, rva, name, s, r = line.rstrip("\n").split("\t")
    H[0x140000000 + int(rva, 16)] = (h, name)
    SIG[h] = (s, r)
def callers(ea):
    out = set()
    for x in idautils.CodeRefsTo(ea, 0):
        f = ida_funcs.get_func(x)
        if f: out.add(f.start_ea)
    return out
def natives_using(ea, depth=3, show=True, cap=4000):
    seen = {ea: 0}; front = [ea]; found = {}
    for d in range(1, depth + 1):
        nxt = []
        for e in front:
            cs = callers(e)
            if len(cs) > 60 and e != ea: continue  # a common helper: no signal
            for c in cs:
                if c in H: found.setdefault(c, d)
                if c not in seen:
                    seen[c] = d; nxt.append(c)
        front = nxt
        if len(seen) > cap: break
    rows = sorted(found.items(), key=lambda kv: (kv[1], kv[0]))
    if show:
        for c, d in rows:
            h, n = H[c]; s, r = SIG[h]
            print(d, hex(c - 0x140000000), h, (n or "-")[:44].ljust(44), s, "->", r)
    return rows
def callees(ea):
    f = ida_funcs.get_func(ea); out = []
    import idc
    for it in idautils.FuncItems(f.start_ea):
        if idc.print_insn_mnem(it) == "call":
            t = idc.get_operand_value(it, 0)
            if t not in out: out.append(t)
    return out
