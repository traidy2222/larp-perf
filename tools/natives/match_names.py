# Names unnamed natives from their place: within a block, handlers are in
# alphabetical order of their real names, so an unnamed run between two named
# natives takes names from between theirs. Candidates come from RDR2's list
# (and GTA V's, if present). Writes natives-guesses.tsv.
import json, os, sys

S = os.path.dirname(os.path.abspath(__file__))
ROOT = sys.argv[1] if len(sys.argv) > 1 else "."

survey = [json.loads(l) for l in open(os.path.join(S, "natives-survey.jsonl"))]
survey.sort(key=lambda r: int(r["rva"], 16))

def load_names(path):
    if not os.path.exists(path):
        return {}
    d = json.load(open(path, encoding="utf-8"))
    if "namespaces" in d:
        d = d["namespaces"]
    out = {}
    for ns, v in d.items():
        items = v.values() if isinstance(v, dict) else v
        for it in items:
            if isinstance(it, dict) and it.get("name") and not it["name"].startswith("_"):
                params = it.get("params") or []
                out[it["name"]] = (ns, len(params), it.get("return_type") or it.get("results") or "")
    return out

rdr = load_names(os.path.join(S, "rdr3db", "natives.json"))
gta5 = load_names(os.path.join(S, "gta5db", "natives.json"))
cands_all = dict(gta5)
cands_all.update(rdr)
known = {r["name"] for r in survey if r["name"]}
# Community names starting with `_` are guesses: they don't anchor the order.
def anchor(r):
    return r["name"] and not r["name"].startswith("_")

# Blocks: split where the anchors' order goes backwards.
blocks, cur, last = [], [], None
for r in survey:
    if anchor(r):
        if last is not None and r["name"] < last:
            blocks.append(cur)
            cur = []
        last = r["name"]
    cur.append(r)
blocks.append(cur)

names_sorted = sorted(n for n in cands_all if n not in known)
import bisect

def between(lo, hi):
    i = bisect.bisect_right(names_sorted, lo or "")
    j = bisect.bisect_left(names_sorted, hi) if hi else len(names_sorted)
    return names_sorted[i:j]

def slots(r):
    return r["arg_bytes"] // 8

rows = []
stats = {"unique": 0, "aligned": 0, "none": 0, "runs": 0}
for b in blocks:
    idx = [i for i, r in enumerate(b) if anchor(r)]
    edges = [-1] + idx + [len(b)]
    for a, z in zip(edges, edges[1:]):
        run = b[a + 1 : z]
        run = [r for r in run if not r["name"] or r["name"].startswith("_")]
        if not run:
            continue
        stats["runs"] += 1
        lo = b[a]["name"] if a >= 0 else None
        hi = b[z]["name"] if z < len(b) else None
        if lo is None or hi is None:
            # A block's edge: only one side bounds it; too loose to name.
            for r in run:
                rows.append((r, [], "edge"))
            continue
        c = between(lo, hi)
        if not c:
            stats["none"] += len(run)
            for r in run:
                rows.append((r, [], "none"))
        elif len(c) == len(run):
            stats["unique"] += len(run)
            for r, n in zip(run, c):
                rows.append((r, [n], "unique"))
        else:
            # Ordered alignment: each native takes candidates in order; list
            # the window of candidates each could be.
            k, m = len(run), len(c)
            for i, r in enumerate(run):
                lo_i = i
                hi_i = m - (k - i)
                win = c[lo_i : hi_i + 1] if m >= k else c
                rows.append((r, win[:8], f"window {len(win)}"))
            stats["aligned"] += len(run)

out = os.path.join(S, "natives-guesses.tsv")
with open(out, "w") as f:
    for r, c, how in rows:
        f.write("\t".join([r["hash"], r["rva"], r["name"] or "", r["ns"], str(slots(r)), "ret" if r["returns"] else "", how, " ".join(c)]) + "\n")
print(len(blocks), "blocks;", stats, "->", out)
