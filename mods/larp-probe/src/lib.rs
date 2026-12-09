//! larp_probe: live reverse engineering. Rebuild and drop the DLL in the
//! mods folder while the game runs; larp reloads it.
//!
//! `mod probe base <hex>`: the title's base this run (larp's log, "mapped at").
//! `mod probe call <rva> [args]`: calls title+rva(args) under the native
//! lock; args are integers (hex with 0x). Prints rax.
//! `mod probe pool <thread> <type> <id>`: removes an object from a script
//! thread's object pool (blip 16, volume 26, item set 25, ...).
//! `mod probe read <addr|+rva> [bytes]`: hex dump.
//!
//! Nothing here is guarded: a wrong address crashes the game.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use larp_mod_api::{Mod, larp_mod};

mod mirror;
mod watch;

larp_mod!("probe", main);

static BASE: AtomicUsize = AtomicUsize::new(0);

/// `lock(&native_lock)` / `unlock(&native_lock)` and the lock itself.
const LOCK: usize = 0x4B40;
const UNLOCK: usize = 0x4D9_DAB0;
const NATIVE_LOCK: usize = 0xAAD_44E0;
/// Script thread by id; its object pool at +378h; the pool's
/// vtable+A8h: `remove(pool, type, id, 0, 1) -> bool`.
const THREAD_BY_ID: usize = 0x4F6_1F30;
const THREAD_POOL_AT: usize = 0x378;

fn num(t: &str) -> Option<u64> {
    let t = t.trim();
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix('+')) {
        u64::from_str_radix(h, 16).ok()
    } else {
        t.parse().ok().or_else(|| u64::from_str_radix(t, 16).ok())
    }
}

/// Calls `title+rva` with up to six integer arguments, under the native lock.
fn call(rva: usize, a: &[u64]) -> u64 {
    let base = BASE.load(Ordering::Relaxed);
    let mut x = [0u64; 6];
    for (slot, v) in x.iter_mut().zip(a) {
        *slot = *v;
    }
    // SAFETY: none: the caller names the function and its arguments; this
    // is a probe and a wrong call faults.
    unsafe {
        let lock: extern "system" fn(usize) = std::mem::transmute(base + LOCK);
        let unlock: extern "system" fn(usize) = std::mem::transmute(base + UNLOCK);
        let f: extern "system" fn(u64, u64, u64, u64, u64, u64) -> u64 = std::mem::transmute(base + rva);
        lock(base + NATIVE_LOCK);
        let r = f(x[0], x[1], x[2], x[3], x[4], x[5]);
        unlock(base + NATIVE_LOCK);
        r
    }
}

/// A ped's inventory, from its script handle (`title+0x4DD470`).
fn inventory(handle: u64) -> usize {
    call(0x4D_D470, &[handle]) as usize
}

/// The inventory's items: (set, item pointer, category, item hash, flags).
fn items(inv: usize) -> Vec<(usize, usize, u32, u32, u8)> {
    let mut out = Vec::new();
    for set in 0..8 {
        // SAFETY: none beyond the readability checks: a probe.
        unsafe {
            if !readable(inv + 112 + 8 * set, 8) {
                continue;
            }
            let s = ((inv + 112 + 8 * set) as *const usize).read();
            if !readable(s, 24) {
                continue;
            }
            let (array, count) = (((s + 8) as *const usize).read(), ((s + 16) as *const u16).read() as usize);
            if count > 512 || !readable(array, 8 * count) {
                continue;
            }
            for i in 0..count {
                let item = ((array + 8 * i) as *const usize).read();
                if !readable(item, 72) {
                    continue;
                }
                let data = ((item + 56) as *const usize).read();
                let hash = if readable(data, 16) { ((data + 8) as *const u32).read() } else { 0 };
                out.push((set, item, ((item + 64) as *const u32).read(), hash, ((item + 68) as *const u8).read()));
            }
        }
    }
    out
}

/// The reason hash the game's own gives pass.
const REASON: u32 = 1_136_075_915;

/// Queues "give item" as the game does (`title+0x1BDFA40`); its request id.
fn give(inv: usize, item: u32) -> u32 {
    let mut request = [0u64; 8];
    request[0] = (BASE.load(Ordering::Relaxed) + 0x670_ED20) as u64;
    request[2] = u64::from(REASON);
    request[3] = u64::from(item);
    let (mut id, flags) = (0u32, 0u8);
    call(0x1BD_FA40, &[inv as u64, (&raw mut id) as u64, request.as_mut_ptr() as u64, (&raw const flags) as u64]);
    id
}

/// Equips or unequips an item the inventory holds (`title+0x2ED7000`).
fn wear(inv: usize, item: usize, on: bool) -> u32 {
    let mut out = 0u32;
    call(0x2ED_7000, &[inv as u64, (&raw mut out) as u64, item as u64, u64::from(on), u64::from(REASON)]);
    out
}

/// Puts a clothing item on a ped, as the title's mask code does: a 12-byte
/// description (`title+0x1A67930`), then `title+0x2797AE0`. The result's
/// first word.
fn dress(ped_object: usize, item: u32, variant: u32) -> u32 {
    let mut description = [0u32; 4];
    call(0x1A6_7930, &[description.as_mut_ptr() as u64, u64::from(item), 0, u64::from(variant)]);
    if description[0] == 0 {
        return u32::MAX;
    }
    description[2] = description[2] & 0xFF00_FFFF | 0x000F_0000;
    let (mut out, list) = ([0u32; 4], [0u64; 4]);
    call(0x279_7AE0, &[out.as_mut_ptr() as u64, ped_object as u64, 1, description.as_ptr() as u64, 0, list.as_ptr() as u64]);
    out[0]
}

/// A native called the way a script thread would: `thread` a live script
/// thread (`mod diag`); its context
/// goes in TLS+1478h, a frame for its program on the context's frame stack,
/// and its arena (id at thread+378h) is entered, as the title's scheduler
/// does. Gives the result slots and, while still in the arena, the first
/// 96 bytes at the first slot when that is a pointer.
/// The arena `ncall` enters (`mod probe arena <n>`); u32::MAX: the thread's.
static ARENA: AtomicU32 = AtomicU32::new(u32::MAX);

/// An out variable for `ncall` (slot value 0xFEEDF00D).
static mut OUT: [u64; 16] = [0; 16];

fn ncall(thread: usize, handler_rva: usize, slots: &[u64], as_id: Option<u32>) -> Vec<String> {
    let base = BASE.load(Ordering::Relaxed);
    let mut said = Vec::new();
    // SAFETY: none (a probe).
    unsafe {
        // The title's TLS block. larp maps the title as a library, sets its
        // _tls_index to 0 and turns each `mov rax, gs:[58h]` into `call
        // thunk` (`mov rax, gs:[58h]; lea rax, [rax + index*8]; ret`). Take
        // the index from the thunk the load at title+0x4BEC3AC calls.
        let tls_array: usize;
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) tls_array);
        let site = base + 0x4BE_C3AC;
        let index = if (site as *const u8).read() == 0xE8 {
            let thunk = (site as isize + 5 + ((site + 1) as *const i32).read_unaligned() as isize) as usize;
            ((thunk + 12) as *const u32).read_unaligned() as usize / 8
        } else {
            0
        };
        let tls = ((tls_array + index * 8) as *const usize).read();
        said.push(format!("tls index {index} block {tls:#x}"));
        // Arena (first, as larp does).
        let mut guard = [0u32; 4];
        let entered = ((tls + 0x1470) as *const usize).read() == 0;
        if entered {
            let enter: extern "system" fn(*mut u32, u32) = std::mem::transmute(base + 0x64_4B10);
            let begin: extern "system" fn() = std::mem::transmute(base + 0x64_4EF0);
            // Threads the scheduler's first loop runs keep their arena id at
            // +378h; others (the story's class, title+0x6308290) hold -1
            // there and run in arena 0.
            let id = ((thread + 0x378) as *const u32).read();
            let over = ARENA.load(Ordering::Relaxed);
            let id = if over != u32::MAX { over } else if id < 4 { id } else { 0 };
            said.push(format!("arena {id}"));
            enter(guard.as_mut_ptr(), id);
            begin();
        }
        let holder = (tls + 0x1478) as *mut usize;
        let before = holder.read();
        let context = ((thread + 0x388) as *const usize).read();
        holder.write(context);
        // Frame.
        let first = ((context + 0x40) as *const usize).read();
        let top = ((context + 0x48) as *const usize).read();
        let program = ((thread + 0x380) as *const usize).read();
        let mut locals = [0u64; 64];
        let pushed = top < first;
        if pushed {
            let f = first as *mut u64;
            for i in 0..7 {
                f.add(i).write(0);
            }
            f.write(((program + 0xE8) as *const u64).read());
            f.add(1).write(program as u64);
            f.add(3).write(locals.as_mut_ptr() as u64);
            ((context + 0x48) as *mut usize).write(first);
        }
        // Optionally answer as another script's id (thread+348h), for a
        // native that checks the current script's class (vtable+58h).
        let id_at = (thread + 0x348) as *mut u32;
        let own_id = id_at.read();
        if let Some(a) = as_id {
            id_at.write(a);
        }
        let mut args = [0u64; 32];
        args[..slots.len()].copy_from_slice(slots);
        // 0xFEEDF00D in a slot stands for a pointer to OUT (read it later
        // with `mod probe out`).
        let out_at = std::ptr::addr_of_mut!(OUT) as u64;
        for a in args.iter_mut() {
            if *a == 0xFEED_F00D {
                *a = out_at;
            }
        }
        let mut out = [0u64; 16];
        let mut ctx = [args.as_mut_ptr() as u64, out.as_mut_ptr() as u64, slots.len() as u64, 0];
        let lock: extern "system" fn(usize) = std::mem::transmute(base + LOCK);
        let unlock: extern "system" fn(usize) = std::mem::transmute(base + UNLOCK);
        let handler: extern "system" fn(*mut u64) = std::mem::transmute(base + handler_rva);
        lock(base + NATIVE_LOCK);
        if handler_rva == 0x4BC_8CF0 && !slots.is_empty() {
            // CREATE_PED's gates in its core (title+0x115B2F0), in order.
            let pool = ((base + 0xAAD_3CD0) as *const usize).read();
            let (used, cap) = (((pool + 24) as *const u32).read(), ((pool + 28) as *const u32).read());
            let mut id = 0u32;
            let current: extern "system" fn(*mut u32) = std::mem::transmute(base + 0x4F6_1E80);
            current(&mut id);
            let by_id: extern "system" fn(u32) -> usize = std::mem::transmute(base + 0x4F6_1F30);
            let t = if id != 0 { by_id(id) } else { 0 };
            let state = if t != 0 { ((t + 836) as *const u8).read() } else { 0xFF };
            // What sub_144F61E80 builds that from: context->thread+0x348, the
            // registry at title+0x98C1840, its +836 state and vtable+88.
            let ctx_now = ((tls + 0x1478) as *const usize).read();
            let raw = ((((ctx_now + 8) as *const usize).read() + 0x348) as *const u32).read();
            let obj = by_id(raw);
            let (ostate, vcheck) = if obj != 0 {
                let vt = (obj as *const usize).read();
                let f = ((vt + 88) as *const usize).read();
                let ok = if f == base + 0x4870 {
                    1
                } else {
                    let g: extern "system" fn(usize) -> u8 = std::mem::transmute(f);
                    g(obj)
                };
                (((obj + 836) as *const u8).read(), ok)
            } else {
                (0xFF, 0xFF)
            };
            said.push(format!(
                "id gate: thread+0x348 {raw:#x}; registry object {obj:#x} state {ostate} (7 = dead) vtable+88 {vcheck}"
            ));
            let mut index = [0u32; 8];
            let lookup: extern "system" fn(u64, *mut u32, u64) -> usize = std::mem::transmute(base + 0xBF810);
            let info = lookup(slots[0], index.as_mut_ptr(), 0);
            let kind = if info != 0 { ((info + 153) as *const u8).read() & 7 } else { 0xFF };
            said.push(format!(
                "gates: ped pool {used}/{cap}; current thread id {id:#x} at {t:#x} state {state}; model info {info:#x} index {:#x} kind {kind} (6 = ped)",
                index[0]
            ));
        }
        handler(ctx.as_mut_ptr());
        unlock(base + NATIVE_LOCK);
        id_at.write(own_id);
        said.push(format!("arena entered {entered}, frame pushed {pushed}; result {:x?}", &out[..4]));
        let p = out[0] as usize;
        if p > 0x10000 && p % 8 == 0 && readable(p, 96) {
            let q: Vec<String> = (0..12).map(|i| format!("{:016x}", ((p + 8 * i) as *const u64).read())).collect();
            said.push(format!("at {p:#x}: {}", q.join(" ")));
            let ty = (p as *const usize).read();
            if ty > 0x10000 && readable(ty, 0x80) {
                let q: Vec<String> = (0..16).map(|i| format!("{:016x}", ((ty + 8 * i) as *const u64).read())).collect();
                said.push(format!("its +0 at {ty:#x}: {}", q.join(" ")));
            }
        }
        if entered {
            let end: extern "system" fn() = std::mem::transmute(base + 0x64_5130);
            let leave: extern "system" fn(*mut u32) = std::mem::transmute(base + 0x64_4920);
            end();
            leave(guard.as_mut_ptr());
        }
        if pushed {
            std::ptr::write_bytes(first as *mut u8, 0, 0x38);
            ((context + 0x48) as *mut usize).write(top);
        }
        holder.write(before);
    }
    said
}

unsafe extern "system" {
    fn VirtualQuery(at: *const u8, info: *mut [usize; 6], size: usize) -> usize;
}

/// `len` bytes at `at` are committed and readable.
fn readable(at: usize, len: usize) -> bool {
    let mut info = [0usize; 6];
    // SAFETY: a query of our own address space into our buffer.
    if unsafe { VirtualQuery(at as *const u8, &mut info, 48) } == 0 {
        return false;
    }
    let (start, size) = (info[0], info[3]);
    let state = info[4] as u32;
    let protect = (info[4] >> 32) as u32;
    state == 0x1000 && protect & 0x66 != 0 && protect & 0x100 == 0 && at + len <= start + size
}

fn pool_remove(thread: u32, kind: u16, id: u32) -> String {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: none (a probe): the title's thread lookup and the pool's
    // remove, as REMOVE_BLIP does it, under the native lock.
    unsafe {
        let lock: extern "system" fn(usize) = std::mem::transmute(base + LOCK);
        let unlock: extern "system" fn(usize) = std::mem::transmute(base + UNLOCK);
        let by_id: extern "system" fn(u32) -> usize = std::mem::transmute(base + THREAD_BY_ID);
        lock(base + NATIVE_LOCK);
        let t = by_id(thread);
        let said = if t == 0 {
            "no such thread".to_owned()
        } else {
            let pool = ((t + THREAD_POOL_AT) as *const usize).read();
            if pool == 0 {
                "the thread has no pool".to_owned()
            } else {
                let vtable = (pool as *const usize).read();
                let remove: extern "system" fn(usize, u64, u64, u64, u8) -> u8 = std::mem::transmute(((vtable + 0xA8) as *const usize).read());
                format!("pool {pool:#x}: remove -> {}", remove(pool, u64::from(kind), u64::from(id), 0, 1))
            }
        };
        unlock(base + NATIVE_LOCK);
        said
    }
}

/// The model store (title+0x76D5CD0, as `sub_1400BF810` reads it): +4 the
/// bucket count; bucket `b` at +8 + b*0x58: +4 its key count, +8 the keys
/// (u64 model hashes), +18h their store indices (u32). A model's info
/// (`sub_1400BF810(key, &index, 1)`) has its kind at +153 & 7 (6 a ped).
const MODEL_STORE: usize = 0x76D_5CD0;
const MODEL_INFO: usize = 0xBF810;

fn models(want: Option<u64>) -> Vec<String> {
    let base = BASE.load(Ordering::Relaxed);
    let mut by_kind: std::collections::BTreeMap<u8, (usize, Vec<u64>)> = Default::default();
    // SAFETY: none (a probe): the title's own lookup over its own store, under the native lock.
    unsafe {
        let lock: extern "system" fn(usize) = std::mem::transmute(base + LOCK);
        let unlock: extern "system" fn(usize) = std::mem::transmute(base + UNLOCK);
        let info_of: extern "system" fn(u64, *mut u32, u8) -> usize = std::mem::transmute(base + MODEL_INFO);
        lock(base + NATIVE_LOCK);
        let store = base + MODEL_STORE;
        let buckets = ((store + 4) as *const u32).read() as usize;
        for b in 0..buckets {
            let bucket = store + 8 + b * 0x58;
            let n = ((bucket + 4) as *const u32).read() as usize;
            let keys = ((bucket + 8) as *const usize).read();
            for i in 0..n {
                let key = ((keys + i * 8) as *const u64).read();
                let mut index = 0u32;
                let info = info_of(key, &raw mut index, 1);
                if info == 0 {
                    continue;
                }
                let kind = ((info + 153) as *const u8).read() & 7;
                let e = by_kind.entry(kind).or_default();
                e.0 += 1;
                if want.is_none_or(|w| w as u8 == kind) && e.1.len() < if want.is_some() { 40 } else { 4 } {
                    e.1.push(key);
                }
            }
        }
        unlock(base + NATIVE_LOCK);
        let mut out = vec![format!("{buckets} buckets")];
        for (k, (count, keys)) in by_kind {
            out.push(format!("kind {k}: {count} models; {}", keys.iter().map(|k| format!("{k:016x}")).collect::<Vec<_>>().join(" ")));
        }
        out
    }
}

/// The blip pool: +0 items, +8 item size, +0Ch slots, +28h per-slot flags
/// (u32: high byte the generation, `& [+30h]` in use). A handle is
/// `slot << 8 | generation`. An item's +B0h is the blip's object (vtable
/// +28h: `coords(object, &out)`), +140h its id, +14Ah being removed.
const BLIP_POOL: usize = 0x7BC_6828;

fn blips() -> Vec<String> {
    let base = BASE.load(Ordering::Relaxed);
    let mut said = Vec::new();
    // SAFETY: none (a probe): the title's blip pool, read under the native lock.
    unsafe {
        let lock: extern "system" fn(usize) = std::mem::transmute(base + LOCK);
        let unlock: extern "system" fn(usize) = std::mem::transmute(base + UNLOCK);
        lock(base + NATIVE_LOCK);
        let pool = ((base + BLIP_POOL) as *const usize).read();
        if pool != 0 {
            let items = (pool as *const usize).read();
            let size = ((pool + 8) as *const u32).read() as usize;
            let slots = ((pool + 0xC) as *const u32).read() as usize;
            let flags = ((pool + 0x28) as *const usize).read();
            let mask = ((pool + 0x30) as *const u32).read();
            said.push(format!("pool {pool:#x}: {slots} slots of {size:#x} bytes, mask {mask:#x}"));
            for i in 0..slots.min(4096) {
                let f = ((flags + 4 * i) as *const u32).read();
                if mask & !f != 0 {
                    continue;
                }
                let item = items + size * i;
                let handle = (i << 8) | ((f >> 24) & 0x7F) as usize;
                let object = ((item + 0xB0) as *const usize).read();
                let mut xyz = [0f32; 4];
                let mut vt = 0;
                if object != 0 {
                    vt = (object as *const usize).read();
                    let coords: extern "system" fn(usize, *mut f32) = std::mem::transmute(((vt + 0x28) as *const usize).read());
                    coords(object, xyz.as_mut_ptr());
                }
                said.push(format!(
                    "blip {handle:#x} item {item:#x} id {:#x} obj vt +{:x} at ({:.1}, {:.1}, {:.1})",
                    ((item + 0x140) as *const u32).read(),
                    vt.wrapping_sub(base),
                    xyz[0],
                    xyz[1],
                    xyz[2]
                ));
            }
        }
        unlock(base + NATIVE_LOCK);
    }
    said
}

unsafe extern "system" {
    fn VirtualAlloc(at: *mut u8, size: usize, kind: u32, protect: u32) -> *mut u8;
    fn VirtualProtect(at: *mut u8, size: usize, protect: u32, old: *mut u32) -> i32;
    fn RtlCaptureStackBackTrace(skip: u32, count: u32, frames: *mut usize, hash: *mut u32) -> u16;
}

/// The blip store's add (`add(store, kind, &description) -> item`): its
/// first 13 bytes (pushes, sub rsp, cmp [r8], 0) are moved to a trampoline
/// and replaced by `mov rax, hook; jmp rax`.
const STORE_ADD: usize = 0xC1_C150;
const STORE_ADD_ENTRY: [u8; 13] = [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x49, 0x83, 0x38, 0x00];
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static ADDS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

extern "system" fn store_add(store: usize, kind: u32, description: usize) -> usize {
    // SAFETY: the trampoline runs the moved bytes and jumps back into the function.
    let original: extern "system" fn(usize, u32, usize) -> usize = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    let item = original(store, kind, description);
    let base = BASE.load(Ordering::Relaxed);
    let mut frames = [0usize; 16];
    // SAFETY: a walk of this thread's stack into our buffer.
    let n = unsafe { RtlCaptureStackBackTrace(1, 16, frames.as_mut_ptr(), std::ptr::null_mut()) } as usize;
    let title: Vec<String> = frames[..n].iter().map(|f| f.wrapping_sub(base)).filter(|r| *r < 0x0C00_0000).map(|r| format!("{r:x}")).collect();
    // SAFETY: the item the add returned (a blip record), when there is one.
    let id = if item != 0 { unsafe { ((item + 0x140) as *const u32).read() } } else { 0 };
    // SAFETY: the map-icon update's "record being processed" (title+9E255E8), and its first words.
    let (node, words) = unsafe {
        let node = ((base + 0x9E2_55E8) as *const usize).read();
        let words: Vec<String> =
            if node != 0 { (0..8).map(|i| format!("{:x}", ((node + 8 * i) as *const usize).read())).collect() } else { Vec::new() };
        (node, words)
    };
    let mut adds = ADDS.lock().unwrap_or_else(|e| e.into_inner());
    if adds.len() < 200 {
        adds.push(format!("add kind {kind:#x} -> {id:#x} item {item:#x} node {node:#x} [{}] from {}", words.join(" "), title.join(" ")));
    }
    item
}

fn hook_store_add() -> String {
    let base = BASE.load(Ordering::Relaxed);
    let target = base + STORE_ADD;
    // SAFETY: none (a probe): live patching of the title's code; another
    // thread entering the function mid-write can fault.
    unsafe {
        if std::slice::from_raw_parts(target as *const u8, 13) != STORE_ADD_ENTRY {
            return "not the expected bytes (already hooked?)".into();
        }
        let tramp = VirtualAlloc(std::ptr::null_mut(), 64, 0x3000, 0x40);
        if tramp.is_null() {
            return "no memory".into();
        }
        let mut t = STORE_ADD_ENTRY.to_vec();
        t.extend_from_slice(&[0x48, 0xB8]);
        t.extend_from_slice(&((target + 13) as u64).to_le_bytes());
        t.extend_from_slice(&[0xFF, 0xE0]);
        std::ptr::copy_nonoverlapping(t.as_ptr(), tramp, t.len());
        TRAMPOLINE.store(tramp as usize, Ordering::Release);
        let mut patch = vec![0x48, 0xB8];
        patch.extend_from_slice(&(store_add as *const () as usize as u64).to_le_bytes());
        patch.extend_from_slice(&[0xFF, 0xE0, 0x90]);
        let mut old = 0;
        VirtualProtect(target as *mut u8, 13, 0x40, &mut old);
        std::ptr::copy_nonoverlapping(patch.as_ptr(), target as *mut u8, 13);
        VirtualProtect(target as *mut u8, 13, old, &mut old);
    }
    "hooked".into()
}

fn unhook_store_add() {
    if TRAMPOLINE.swap(0, Ordering::AcqRel) == 0 {
        return;
    }
    let target = BASE.load(Ordering::Relaxed) + STORE_ADD;
    // SAFETY: none (a probe): puts the function's own bytes back.
    unsafe {
        let mut old = 0;
        VirtualProtect(target as *mut u8, 13, 0x40, &mut old);
        std::ptr::copy_nonoverlapping(STORE_ADD_ENTRY.as_ptr(), target as *mut u8, 13);
        VirtualProtect(target as *mut u8, 13, old, &mut old);
    }
}

/// `bend`: a rotation held on one bone, written every tick.
static BEND: std::sync::Mutex<Option<Bend>> = std::sync::Mutex::new(None);

struct Bend {
    ped: u64,
    bone: usize,
    model_space: bool,
    quat: [u32; 4],
    ticks: u32,
    overwritten: u32,
}

/// The ped's pose buffer and bone count (its vtable+A8h, title+0x4E258A0),
/// looked up each time: the buffer moves.
fn skeleton(ped: u64) -> Option<(usize, usize)> {
    let s = call(0x4E2_58A0, &[ped]) as usize;
    // SAFETY: none (a probe): the layout read from title+0x4FB4F10.
    unsafe { (s != 0).then(|| (*(s as *const usize), *((s + 0x1D8) as *const u32) as usize)) }
}

fn bend_tick() {
    let mut held = BEND.lock().unwrap_or_else(|e| e.into_inner());
    let Some(b) = held.as_mut() else { return };
    let Some((buffer, n)) = skeleton(b.ped) else { return };
    if buffer == 0 || b.bone >= n {
        return;
    }
    let at = (buffer + 48 * b.bone + if b.model_space { 48 * n + 48 } else { 0 }) as *mut [u32; 4];
    // SAFETY: none (a probe): a bone inside the buffer just looked up.
    unsafe {
        b.overwritten += u32::from(b.ticks > 0 && at.read_unaligned() != b.quat);
        at.write_unaligned(b.quat);
    }
    b.ticks += 1;
}

fn main(m: Mod) {
    m.on_tick(bend_tick);
    m.on_unload(unhook_store_add);
    m.on_unload(watch::stop);
    m.on_unload(|| mirror::unhook(BASE.load(Ordering::Relaxed)));
    let me = m.clone();
    m.on_command("probe", move |line| {
        let w: Vec<&str> = line.split_whitespace().collect();
        let base = BASE.load(Ordering::Relaxed);
        match w.as_slice() {
            ["base", b] => match num(b) {
                Some(b) => {
                    BASE.store(b as usize, Ordering::Relaxed);
                    me.reply(&format!("base {b:#x}"));
                }
                None => me.reply("base: not a number"),
            },
            _ if base == 0 => me.reply("first: probe base <hex> (larp's log, `mapped at`)"),
            // bend <ped> <bone> <l|m> | bend off | bend
            ["bend", ped, bone, space] => {
                let (Some(ped), Some(bone)) = (num(ped), num(bone)) else { return me.reply("bend <ped> <bone> <l|m>") };
                let h = std::f32::consts::FRAC_1_SQRT_2.to_bits();
                *BEND.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(Bend { ped, bone: bone as usize, model_space: *space == "m", quat: [h, 0, 0, h], ticks: 0, overwritten: 0 });
                me.reply(&format!("skeleton {:x?}", skeleton(ped)));
            }
            ["bend", rest @ ..] => {
                let mut held = BEND.lock().unwrap_or_else(|e| e.into_inner());
                me.reply(&held.as_ref().map_or("not bending".to_owned(), |b| format!("{} ticks, overwritten in between {}", b.ticks, b.overwritten)));
                if rest.first() == Some(&"off") {
                    *held = None;
                }
            }
            // watch <w|rw> <addr>... | watch off | watch
            ["watch", "off"] => {
                watch::stop();
                me.reply("watch off");
            }
            ["watch", kind, at @ ..] => {
                let at: Vec<u64> = at.iter().filter_map(|a| num(a)).collect();
                me.reply(&format!("watching {at:x?} on {} threads", watch::start(&at, *kind == "rw")));
            }
            ["watch"] => {
                for line in watch::report(base) {
                    me.reply(&line);
                }
                me.reply("watch: end");
            }
            // mirror <ped> <bones> | mirror off | mirror
            ["mirror", "off"] => {
                mirror::unhook(base);
                me.reply("mirror off");
            }
            ["mirror", ped, bones] => {
                let (Some(ped), Some(bones)) = (num(ped), num(bones)) else { return me.reply("mirror <ped> <bones>") };
                let source = call(0x4E2_58A0, &[ped]) as usize;
                mirror::BONES.store(bones as usize, Ordering::Relaxed);
                mirror::SOURCE.store(source, Ordering::Release);
                me.reply(&format!("source {source:#x}, hooked {}", mirror::hook(base)));
            }
            ["mirror"] => me.reply(&format!(
                "composed {}, copied {}, last bone count {}",
                mirror::COMPOSED.load(Ordering::Relaxed),
                mirror::COPIED.load(Ordering::Relaxed),
                mirror::SEEN.load(Ordering::Relaxed)
            )),
            // bones <min>: pool peds with at least that many bones.
            ["bones", min] => {
                let min = num(min).unwrap_or(0) as usize;
                // SAFETY: none (a probe): the ped pool and each ped's skeleton.
                unsafe {
                    let pool = *((base + 0xABB_E7C0 + 24) as *const usize);
                    let (items, size, cap) = (*(pool as *const usize), *((pool + 8) as *const u32) as usize, *((pool + 12) as *const u32) as usize);
                    let (flags, mask) = (*((pool + 40) as *const *const u32), *((pool + 48) as *const u32));
                    for i in 0..cap {
                        if *flags.add(i) & mask != mask {
                            continue;
                        }
                        let ped = (items + i * size) as u64;
                        let s = call(0x4E2_58A0, &[ped]) as usize;
                        if s == 0 {
                            continue;
                        }
                        let n = *((s + 0x1D8) as *const u32) as usize;
                        if n >= min {
                            let p = *((ped + 0x70) as *const [f32; 3]);
                            me.reply(&format!("{ped:#x} skeleton {s:#x} bones {n} at {p:.1?}"));
                        }
                    }
                }
                me.reply("bones: end");
            }
            ["big"] => {
                for e in mirror::BIG.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
                    me.reply(&format!("skeleton {:#x} bones {} composed {}", e.0, e.1, e.2));
                }
                me.reply("big: end");
            }
            // tree <ped> <file>: per shared bone its parent and model position.
            ["tree", ped, file] => {
                let s = num(ped).map_or(0, |p| call(0x4E2_58A0, &[p]) as usize);
                if s == 0 {
                    return me.reply("tree: no skeleton");
                }
                let mut out = String::new();
                // SAFETY: none (a probe): the skeleton's own tables.
                unsafe {
                    let shared = *((s + 0x1D0) as *const u32) as usize;
                    let n = *((s + 0x1D8) as *const u32) as usize;
                    let buffer = *(s as *const usize);
                    let parents = *((*((s + 0x18) as *const usize) + 0x40) as *const *const i16);
                    for i in 0..shared {
                        let q = *((buffer + 48 * (n + 1) + 48 * i) as *const [f32; 4]);
                        let t = *((buffer + 48 * (n + 1) + 48 * i + 16) as *const [f32; 3]);
                        out.push_str(&format!("{i} {} {} {} {} {} {} {} {}
", *parents.add(i), t[0], t[1], t[2], q[0], q[1], q[2], q[3]));
                    }
                }
                me.reply(&format!("tree: {:?}", std::fs::write(std::env::temp_dir().join(file), out).map_err(|e| e.kind())));
            }
            // skel <ped>
            ["skel", ped] => me.reply(&format!("{:x?}", num(ped).and_then(skeleton))),
            ["call", rva, args @ ..] => {
                let (Some(rva), Some(a)) = (num(rva), args.iter().map(|a| num(a)).collect::<Option<Vec<u64>>>()) else {
                    return me.reply("call <rva> [ints]");
                };
                let r = call(rva as usize, &a);
                me.reply(&format!("title+{rva:#x}({a:x?}) -> {r:#x}"));
            }
            ["pool", t, k, i] => match (num(t), num(k), num(i)) {
                (Some(t), Some(k), Some(i)) => me.reply(&format!("thread {t} type {k} id {i:#x}: {}", pool_remove(t as u32, k as u16, i as u32))),
                _ => me.reply("pool <thread> <type> <id>"),
            },
            // pools [id]: the entity pools (title+0xABBE7C0); with an id, that
            // pool's live items with the byte at +0xFA and the script guid.
            ["pools", rest @ ..] => {
                let only = rest.first().and_then(|v| num(v));
                // SAFETY: none (a probe): the title's own pool tables.
                unsafe {
                    for id in 0..32usize {
                        let pool = *((base + 0xABB_E7C0 + id * 8) as *const usize);
                        if pool == 0 || only.is_some_and(|o| o as usize != id) {
                            continue;
                        }
                        let items = *(pool as *const usize);
                        let size = *((pool + 8) as *const u32) as usize;
                        let cap = *((pool + 12) as *const u32) as usize;
                        let count = *((pool + 16) as *const u32);
                        let flags = *((pool + 40) as *const *const u32);
                        let mask = *((pool + 48) as *const u32);
                        me.reply(&format!("pool {id}: size {size:#x} cap {cap} count {count}"));
                        if only.is_none() {
                            continue;
                        }
                        let mut shown = 0;
                        for i in 0..cap {
                            if *flags.add(i) & mask != mask || shown == 60 {
                                continue;
                            }
                            shown += 1;
                            let item = items + i * size;
                            let kind = if size > 0xFA { *((item + 0xFA) as *const u8) } else { 0 };
                            let mut guid = [0u64; 2];
                            call(0x1FB_BAC0, &[item as u64, guid.as_mut_ptr() as u64, 2]);
                            me.reply(&format!("  {item:#x} kind {kind} g:{:016x},{:016x}", guid[0], guid[1]));
                        }
                    }
                }
            }
            ["write", at, bytes @ ..] => {
                let Some(mut a) = num(at).map(|a| a as usize) else { return me.reply("write <addr|+rva> <hex bytes>") };
                if at.starts_with('+') {
                    a += base;
                }
                let Some(b) = bytes.iter().map(|b| u8::from_str_radix(b, 16).ok()).collect::<Option<Vec<u8>>>() else {
                    return me.reply("write: bytes in hex");
                };
                // SAFETY: none (a probe): the address the caller named, written under the native lock.
                unsafe {
                    let lock: extern "system" fn(usize) = std::mem::transmute(base + LOCK);
                    let unlock: extern "system" fn(usize) = std::mem::transmute(base + UNLOCK);
                    lock(base + NATIVE_LOCK);
                    // Code pages are not writable as mapped.
                    let mut old = 0;
                    VirtualProtect(a as *mut u8, b.len(), 0x40, &mut old);
                    std::ptr::copy_nonoverlapping(b.as_ptr(), a as *mut u8, b.len());
                    VirtualProtect(a as *mut u8, b.len(), old, &mut old);
                    unlock(base + NATIVE_LOCK);
                }
                me.reply(&format!("wrote {} bytes at {a:#x}", b.len()));
            }
            ["ncall", thread, rva, slots @ ..] => {
                let (Some(thread), Some(rva)) = (num(thread), num(rva)) else {
                    return me.reply("ncall <thread> <handler rva> [slots, hex with 0x]");
                };
                let Some(slots) = slots.iter().map(|a| num(a)).collect::<Option<Vec<u64>>>() else { return me.reply("slots: numbers") };
                for l in ncall(thread as usize, rva as usize, &slots[..slots.len().min(32)], None) {
                    me.reply(&l);
                }
            }
            ["arena", n] => {
                let v = if *n == "own" { u32::MAX } else { num(n).map(|v| v as u32).unwrap_or(u32::MAX) };
                ARENA.store(v, Ordering::Relaxed);
                me.reply(&format!("ncall arena: {}", if v == u32::MAX { "the thread's".to_string() } else { v.to_string() }));
            }
            ["out"] => {
                // SAFETY: a probe; read while natives may write it.
                let o = unsafe { std::ptr::addr_of!(OUT).read_volatile() };
                me.reply(&format!("out at {:#x}: {:016x?}", std::ptr::addr_of!(OUT) as usize, &o[..8]));
            }
            ["ncallas", thread, as_id, rva, slots @ ..] => {
                let (Some(thread), Some(as_id), Some(rva)) = (num(thread), num(as_id), num(rva)) else {
                    return me.reply("ncallas <thread> <as script id> <handler rva> [slots]");
                };
                let Some(slots) = slots.iter().map(|a| num(a)).collect::<Option<Vec<u64>>>() else { return me.reply("slots: numbers") };
                for l in ncall(thread as usize, rva as usize, &slots[..slots.len().min(32)], Some(as_id as u32)) {
                    me.reply(&l);
                }
            }
            // handle <guid low> <guid high>: a ped's script handle.
            ["handle", lo, hi] => {
                let (Some(lo), Some(hi)) = (num(lo), num(hi)) else { return me.reply("handle <low> <high>") };
                let guid = [lo, hi];
                let object = call(0x526_E340, &[guid.as_ptr() as u64]) as usize;
                // SAFETY: the object the title just gave.
                let handle = if readable(object, 160) { unsafe { ((object + 156) as *const u32).read() } } else { 0 };
                me.reply(&format!("object {object:#x} handle {handle:#x}"));
            }
            // items <handle> [all]: the equipped (or all) items.
            ["items", handle, rest @ ..] => {
                let Some(handle) = num(handle) else { return me.reply("items <handle> [all]") };
                let inv = inventory(handle);
                if inv == 0 {
                    return me.reply("no inventory");
                }
                let all = items(inv);
                me.reply(&format!("inventory {inv:#x}: {} items", all.len()));
                for (set, _, category, hash, flags) in all {
                    if flags & 1 != 0 || !rest.is_empty() {
                        me.reply(&format!("set {set} cat {category:#010x} item {hash:#010x} flags {flags}"));
                    }
                }
            }
            // give <handle> <item> | wear <handle> <item> <0|1>
            ["give", handle, item] => {
                let (Some(handle), Some(item)) = (num(handle), num(item)) else { return me.reply("give <handle> <item>") };
                let inv = inventory(handle);
                if inv == 0 {
                    return me.reply("no inventory");
                }
                me.reply(&format!("give: request {:#x}", give(inv, item as u32)));
            }
            ["wear", handle, item, on] => {
                let (Some(handle), Some(item)) = (num(handle), num(item)) else { return me.reply("wear <handle> <item> <0|1>") };
                let inv = inventory(handle);
                let Some(found) = items(inv).into_iter().find(|i| i.3 == item as u32) else { return me.reply("not held") };
                me.reply(&format!("wear: request {:#x}", wear(inv, found.1, *on == "1")));
            }
            // dress <ped object> <item> [variant]
            ["dress", object, item, rest @ ..] => {
                let (Some(object), Some(item)) = (num(object), num(item)) else { return me.reply("dress <object> <item> [variant]") };
                let variant = rest.first().and_then(|v| num(v)).unwrap_or(0);
                me.reply(&format!("dress: {:#x}", dress(object as usize, item as u32, variant as u32)));
            }
            ["models", rest @ ..] => {
                let want = rest.first().and_then(|k| num(k));
                for l in models(want) {
                    me.reply(&l);
                }
            }
            ["hook"] => me.reply(&hook_store_add()),
            ["adds"] => {
                let all = std::mem::take(&mut *ADDS.lock().unwrap_or_else(|e| e.into_inner()));
                for l in &all {
                    me.reply(l);
                }
                me.reply(&format!("{} adds", all.len()));
            }
            ["blips"] => {
                for l in blips() {
                    me.reply(&l);
                }
            }
            ["read", at, rest @ ..] => {
                let Some(mut a) = num(at).map(|a| a as usize) else { return me.reply("read <addr|+rva> [bytes]") };
                if at.starts_with('+') {
                    a += base;
                }
                let n = rest.first().and_then(|n| num(n)).unwrap_or(64).min(512) as usize;
                // SAFETY: none (a probe): the address the caller named.
                let bytes = unsafe { std::slice::from_raw_parts(a as *const u8, n) };
                for (i, row) in bytes.chunks(16).enumerate() {
                    me.reply(&format!("{:#x}: {}", a + i * 16, row.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")));
                }
            }
            _ => me.reply("probe base|call|pool|read"),
        }
    });
}
