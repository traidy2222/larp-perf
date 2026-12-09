# probe.py: sends `mod probe read` lines through larp's control file and parses the answers.
import os, sys, time, glob, re
CONTROL = os.path.join(os.environ['LOCALAPPDATA'], 'larp', 'control.txt')
LOGS = os.path.join(os.environ['LOCALAPPDATA'], 'larp', 'logs')
log = max(glob.glob(os.path.join(LOGS, 'run-*.log')), key=os.path.getmtime)
_id = [int(time.time()) % 100000 * 10]
def send(text):
    _id[0] += 1
    n = _id[0]
    with open(CONTROL, 'a') as f:
        f.write(f"{n} {text}\n")
    return n
def answer(n, timeout=5):
    # The reply's last line says `ok:`; the ones before it `|`. Wait for the last,
    # or a half-written reply gives half the bytes (and a bad address next).
    end = time.time() + timeout
    pat = re.compile(rf"control {n} (ok:|\|) ?(.*)")
    while time.time() < end:
        found = [m for l in open(log, encoding='utf-8', errors='replace') if (m := pat.search(l))]
        if any(m.group(1) == 'ok:' for m in found):
            return [m.group(2) for m in found]
        time.sleep(0.1)
    return []
def read(addr, n):
    k = send(f"mod probe read 0x{addr:x} {n}")
    out = {}
    for l in answer(k):
        m = re.match(r"0x([0-9a-f]+): ((?:[0-9a-f]{2} ?)+)", l.strip())
        if m:
            out[int(m.group(1), 16)] = bytes.fromhex(m.group(2).replace(' ', ''))
    data = b''
    for a in sorted(out):
        data += out[a]
    if len(data) < n:
        sys.exit(f'short read at {addr:x}: {len(data)} of {n}')
    return data
def u64(b, o): return int.from_bytes(b[o:o+8], 'little')
def u32(b, o): return int.from_bytes(b[o:o+4], 'little')
if __name__ == '__main__':
    arr, count = int(sys.argv[1], 16), int(sys.argv[2])
    ptrs = read(arr, 8 * count)
    for i in range(count):
        p = u64(ptrs, 8 * i)
        it = read(p, 80)
        if len(it) < 72:
            print(i, hex(p), 'short'); continue
        data = u64(it, 56)
        h = u32(read(data, 16), 8) if data else 0
        print(f"{i:2} item {p:#x} cat {u32(it,64):#010x} ({u32(it,64)}) item_hash {h:#010x} flag {it[68]} raw40 {it[40:56].hex()}")
