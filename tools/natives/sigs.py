# Run in the idaq server. For each native handler: the argument slots it reads
# and how (i32, f32, bool, u64, 16-byte guid/vector), and what it writes back.
# Reads natives-ns.tsv, writes natives-sigs.tsv.
import os, json, ida_ua, ida_funcs, idautils, idc, ida_idp
import os as _os, tempfile as _tempfile
# Where the work files are: NATIVES_SCRATCH, else a folder in the temp directory.
SCR = _os.environ.get("NATIVES_SCRATCH", _os.path.join(_tempfile.gettempdir(), "natives"))
BASE = 0x140000000
VOL = {"rax","rcx","rdx","r8","r9","r10","r11"}
def regname(r, w=8):
    return ida_idp.get_reg_name(r, w)
def sig(ea):
    f = ida_funcs.get_func(ea)
    if not f: return None
    a1 = {"rcx"}; args = set(); rets = set()
    slots = {}; ret = None
    for it in idautils.FuncItems(f.start_ea):
        ins = ida_ua.insn_t()
        if not ida_ua.decode_insn(ins, it): continue
        m = ins.get_canon_mnem()
        o0, o1 = ins.ops[0], ins.ops[1]
        if m == "call":
            for s in (a1, args, rets): s -= VOL
            continue
        def base(op): return regname(op.reg) if op.type in (ida_ua.o_displ, ida_ua.o_phrase) else None
        # mov rbx, rcx
        if m == "mov" and o0.type == ida_ua.o_reg and o1.type == ida_ua.o_reg:
            src = regname(o1.reg); dst = regname(o0.reg)
            for s in (a1, args, rets):
                s.discard(dst)
            for s in (a1, args, rets):
                if src in s: s.add(dst)
            continue
        # loads through a1: [a1] -> args, [a1+8] -> rets
        if m == "mov" and o0.type == ida_ua.o_reg and base(o1) in a1 and ida_ua.get_dtype_size(o1.dtype) == 8:
            dst = regname(o0.reg)
            for s in (a1, args, rets): s.discard(dst)
            if o1.addr == 0: args.add(dst)
            elif o1.addr == 8: rets.add(dst)
            continue
        for k in range(3):
            op = ins.ops[k]
            b = base(op)
            if b is None: continue
            size = ida_ua.get_dtype_size(op.dtype)
            off = op.addr if op.type == ida_ua.o_displ else 0
            if b in args and k >= 0:
                if size == 16: kind = "v"
                elif m.startswith(("vmovss","movss","vcvtss","vaddss","vmulss","vcomiss","vucomiss","comiss")): kind = "f"
                elif size == 1: kind = "b"
                elif size == 4: kind = "i"
                elif size == 8: kind = "q"
                else: kind = f"x{size}"
                slots.setdefault(off, kind)
            elif b in rets and k == 0:
                if size == 16: ret = "v"
                elif m.startswith(("vmovss","movss")): ret = "f"
                elif size == 1: ret = ret or "b"
                elif size == 4: ret = ret or "i"
                elif size == 8: ret = "q"
        # a register loaded from somewhere else stops being a pointer
        if o0.type == ida_ua.o_reg and m not in ("cmp","test","push") and not m.startswith("v"):
            dst = regname(o0.reg)
            if not (m == "mov" and base(o1) in a1):
                for s in (a1, args, rets): s.discard(dst)
    out = []
    end = max([o + (16 if k == "v" else 8) for o, k in slots.items()], default=0)
    o = 0
    while o < end:
        k = slots.get(o)
        if k == "v": out.append("v"); o += 16
        else: out.append(k or "?"); o += 8
    return " ".join(out), ret or ""
n = 0
with open(os.path.join(SCR, "natives-sigs.tsv"), "w") as w:
    for line in open(os.path.join(SCR, "natives-ns.tsv")):
        h, rva, name, ns, sure = line.rstrip("\n").split("\t")
        try: s = sig(BASE + int(rva, 16))
        except Exception as e: s = ("ERR " + str(e)[:40], "")
        if s is None: s = ("", "")
        w.write("\t".join([h, rva, name, s[0], s[1]]) + "\n"); n += 1
print("wrote", n)
