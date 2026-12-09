# Lists the title's weapon hashes from its weapon table (found in IDA: the lookup
# at title+0x1A1810), through larp-probe. Needs the game running with
# larp_probe.dll; run from the project root.
#   python tools/natives/probe_weapons.py
import os, re, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from probe_items import log, read, send, answer, u32, u64

def title_base():
    found = None
    for line in open(log, encoding='utf-8', errors='replace'):
        m = re.search(r"mapped at.*?(0x7f[0-9a-fA-F]+)", line)
        if m and found is None:
            found = int(m.group(1), 16)
    return found

def main():
    base = title_base()
    answer(send(f"mod probe base 0x{base:x}"))
    table = u64(read(base + 0xA922FC0, 8), 0)
    heap = u64(read(base + 0xAB83EC0, 8), 0)
    head = read(table, 40)
    count, offsets = u32(head, 20), u64(head, 24)
    print(f"table {table:#x} count {count} flags {head[32]},{head[33]}", file=sys.stderr)
    raw = b''
    for at in range(0, count, 64):
        raw += read(offsets + 4 * at, 4 * min(64, count - at))
    for i in range(count):
        off = u32(raw, 4 * i)
        if off:
            rec = read(heap + off, 48)
            print(f"{u32(rec, 32):08x}")

if __name__ == '__main__':
    main()
