# Run inside the idaq server (exec'd with decomp/xrefs helpers in scope).
# For every native handler in natives-ns.tsv: the argument slots it reads,
# whether it writes a return value, the internal functions it calls (minus the
# native lock pair), and the decompile's first lines. Writes natives-survey.jsonl.
import json, os, re, time
import ida_hexrays, ida_funcs, idautils, idc

HERE = os.path.dirname(os.path.abspath(__file__))
SCRATCH = os.path.dirname(HERE)
BASE = 0x140000000
LOCK = {0x140004B40, 0x144D9DAB0}  # native lock enter/leave around every handler

rows = []
for line in open(os.path.join(SCRATCH, "natives-ns.tsv")):
    h, rva, name, ns, sure = line.rstrip("\n").split("\t")
    rows.append((h, int(rva, 16), name, ns, sure))

out_path = os.path.join(SCRATCH, "natives-survey.jsonl")
done = set()
if os.path.exists(out_path):
    for l in open(out_path):
        done.add(json.loads(l)["hash"])

slot_re = re.compile(r"\*\(_QWORD \*\)a1\)? \+ (\d+)LL|\*\(_QWORD \*\)a1 \+ (\d+)LL|\(\*\(_QWORD \*\)a1 \+ (\d+)\)|_RAX\)? \+ (\d+)|\*\(\(_DWORD \*\)_RAX \+ (\d+)\)|_RAX\[(\d+)\]")
t0 = time.time()
n = 0
with open(out_path, "a") as out:
    for h, rva, name, ns, sure in rows:
        if h in done:
            continue
        if os.path.exists(os.path.join(HERE, "pause")):
            print("paused", flush=True)
            break
        ea = BASE + rva
        rec = {"hash": h, "rva": hex(rva), "name": name, "ns": ns, "sure": sure}
        try:
            c = str(ida_hexrays.decompile(ea))
        except Exception as e:
            c = ""
            rec["err"] = str(e)[:80]
        lines = c.splitlines()
        rec["lines"] = len(lines)
        rec["returns"] = "*(a1 + 8)" in c or "(a1 + 8)" in c or "a1[1]" in c
        offs = set()
        for m in re.finditer(r"\+ (\d+)(?:LL)?\)", c):
            pass
        # slot offsets read from the argument array (*a1)
        for m in re.finditer(r"\*\(_QWORD \*\)a1 \+ (\d+)LL", c):
            offs.add(int(m.group(1)))
        for m in re.finditer(r"_RAX\[(\d+)\]", c):
            offs.add(int(m.group(1)) * 8)
        for m in re.finditer(r"\(_DWORD \*\)_RAX \+ (\d+)\)", c):
            offs.add(int(m.group(1)) * 4)
        rec["arg_bytes"] = max(offs) + 8 if offs else (16 if "vmovups xmm0, xmmword ptr [rax]" in c else 0)
        callees = []
        f = ida_funcs.get_func(ea)
        if f:
            for item in idautils.FuncItems(f.start_ea):
                if idc.print_insn_mnem(item) == "call":
                    t = idc.get_operand_value(item, 0)
                    if t and t not in LOCK and t not in callees:
                        callees.append(t)
        rec["callees"] = [hex(t) for t in callees[:6]]
        body = [l for l in lines if l.strip() and not l.strip().startswith(("//", "__int", "char ", "_BYTE", "_QWORD", "int ", "float ", "double ", "unsigned", "void", "bool", "{", "}"))]
        rec["body"] = "\n".join(l.strip() for l in body[:14])[:900]
        out.write(json.dumps(rec) + "\n")
        n += 1
        if n % 200 == 0:
            out.flush()
            print(f"{n} in {time.time()-t0:.0f}s", flush=True)
print(f"surveyed {n} in {time.time()-t0:.0f}s")
