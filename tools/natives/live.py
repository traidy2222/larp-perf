# Calls natives in the running game from a script, through larp's control file.
#   from live import call, player, guid
#   print(call("IS_PED_IN_ANY_VEHICLE", guid(player()), "i:0").int)
import re
from probe_items import send, answer


class Result:
    def __init__(self, text):
        self.text = text
        m = re.search(r"slots ([0-9a-f]{16}) ([0-9a-f]{16}) ([0-9a-f]{16}) ([0-9a-f]{16})", text)
        self.slots = [int(s, 16) for s in m.groups()] if m else []

    @property
    def raw(self):
        return self.slots[0] if self.slots else None

    @property
    def int(self):
        return None if not self.slots else self.raw & 0xffffffff

    @property
    def bool(self):
        return bool(self.slots) and self.raw & 0xff != 0


def command(text, timeout=8):
    return "\n".join(answer(send(text), timeout))


def call(name, *args, timeout=8):
    return Result(command(" ".join(["mod call", name, *args]), timeout))


def player():
    """The player ped's guid as (high, low)."""
    m = re.search(r"player ([0-9a-f]{16}):([0-9a-f]{16})", command("mod pos"))
    return int(m.group(1), 16), int(m.group(2), 16)


def guid(g):
    return f"g:0x{g[1]:x},0x{g[0]:x}"


def signed(v):
    return v - (1 << 32) if v >= 1 << 31 else v
