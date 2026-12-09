//! A hook on the pose compose (title+0x4DA5740, `(skeleton, ..)`: model
//! space from the bones' local transforms): every other skeleton gets one
//! ped's local transforms first, so they all take its pose.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const COMPOSE: usize = 0x4DA_5740;
/// The 19 bytes moved to the trampoline: eight pushes and `sub rsp, 128h`.
const ENTRY: [u8; 19] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0x28, 0x01, 0x00, 0x00];

/// Set once and kept: threads in the hook go on through it.
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static HOOKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static SOURCE: AtomicUsize = AtomicUsize::new(0);
pub static BONES: AtomicUsize = AtomicUsize::new(0);
/// Big skeletons composed: (skeleton, bones, times).
pub static BIG: std::sync::Mutex<Vec<(usize, u32, u32)>> = std::sync::Mutex::new(Vec::new());
pub static SEEN: AtomicU32 = AtomicU32::new(0);
pub static COPIED: AtomicU32 = AtomicU32::new(0);
pub static COMPOSED: AtomicU32 = AtomicU32::new(0);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(at: usize, len: usize, kind: u32, protect: u32) -> *mut u8;
    fn VirtualProtect(at: *mut u8, len: usize, protect: u32, old: *mut u32) -> i32;
    fn FlushInstructionCache(process: isize, at: *const u8, len: usize) -> i32;
}

/// A bone's transform: rotation (x, y, z, w), position, scale.
#[repr(C)]
#[derive(Clone, Copy)]
struct Bone {
    q: [f32; 4],
    t: [f32; 4],
    s: [f32; 4],
}

fn mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn conj(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

fn turn(q: [f32; 4], v: [f32; 4]) -> [f32; 4] {
    let r = mul(mul(q, [v[0], v[1], v[2], 0.0]), conj(q));
    [r[0], r[1], r[2], v[3]]
}

thread_local! {
    static OWN: std::cell::RefCell<Vec<Bone>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The shared bones (`src`) into `dst`; the ped's own bones past them
/// (hair, clothes) keep their place on the bone they hang from.
///
/// # Safety
/// `skeleton` is the one `dst` belongs to.
unsafe fn put(skeleton: usize, src: &[Bone], dst: &mut [Bone]) {
    OWN.with_borrow_mut(|own| {
        own.clear();
        own.extend_from_slice(dst);
        dst[..src.len()].copy_from_slice(src);
        for i in src.len()..dst.len() {
            // The parent table of the bones past the shared ones
            // (title+0x4DA5A50).
            // SAFETY: by the caller's contract.
            let parent = unsafe { *(*((skeleton + 0x198) as *const *const i16)).add(i - src.len()) };
            let Ok(p) = usize::try_from(parent) else { continue };
            if p >= i {
                continue;
            }
            let back = conj(own[p].q);
            let offset = [own[i].t[0] - own[p].t[0], own[i].t[1] - own[p].t[1], own[i].t[2] - own[p].t[2], 0.0];
            let moved = turn(mul(dst[p].q, back), offset);
            dst[i].q = mul(dst[p].q, mul(back, own[i].q));
            dst[i].t = [dst[p].t[0] + moved[0], dst[p].t[1] + moved[1], dst[p].t[2] + moved[2], own[i].t[3]];
        }
    });
}

type Compose = extern "system" fn(usize, usize, usize, usize) -> usize;

extern "system" fn hooked(skeleton: usize, b: usize, c: usize, d: usize) -> usize {
    COMPOSED.fetch_add(1, Ordering::Relaxed);
    if skeleton != 0 {
        // SAFETY: none (a probe): the skeleton compose was given.
        let n = unsafe { *((skeleton + 0x1D8) as *const u32) };
        if n >= 300 && let Ok(mut big) = BIG.try_lock() {
            if let Some(i) = big.iter().position(|e| e.0 == skeleton) {
                big[i].2 += 1;
            } else if big.len() < 32 {
                big.push((skeleton, n, 1));
            }
        }
    }
    // SAFETY: the trampoline runs the moved bytes and goes on in the title.
    let f: Compose = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    let result = f(skeleton, b, c, d);
    let source = SOURCE.load(Ordering::Acquire);
    let want = BONES.load(Ordering::Relaxed);
    if source != 0 && want != 0 && skeleton != source && skeleton != 0 {
        // SAFETY: none (a probe): two live skeletons' buffers; model space
        // is the second array, 48 * (bones + 1) in.
        unsafe {
            let (from, to) = (*(source as *const usize), *(skeleton as *const usize));
            let (ns, n) = (*((source + 0x1D8) as *const u32) as usize, *((skeleton + 0x1D8) as *const u32) as usize);
            let base = *((skeleton + 0x1D0) as *const u32) as usize;
            if from != 0 && to != 0 && base == *((source + 0x1D0) as *const u32) as usize && base <= ns && base <= n && n < 4096 {
                let src = std::slice::from_raw_parts((from + 48 * (ns + 1)) as *const Bone, base);
                let dst = std::slice::from_raw_parts_mut((to + 48 * (n + 1)) as *mut Bone, n);
                put(skeleton, src, dst);
                SEEN.store(n as u32, Ordering::Relaxed);
                COPIED.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    result
}

fn jump(to: usize) -> [u8; 14] {
    let mut j = [0xFF, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    j[6..].copy_from_slice(&to.to_le_bytes());
    j
}

fn write(at: usize, code: &[u8]) {
    crate::watch::frozen(|| {
        // SAFETY: the title's own function entry, no thread running now.
        unsafe {
            let mut old = 0;
            VirtualProtect(at as *mut u8, code.len(), 0x40, &mut old);
            std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len());
            VirtualProtect(at as *mut u8, code.len(), old, &mut old);
            FlushInstructionCache(-1, at as *const u8, code.len());
        }
    });
}

pub fn hook(base: usize) -> bool {
    if HOOKED.load(Ordering::Acquire) {
        return true;
    }
    let at = base + COMPOSE;
    // SAFETY: the title's code, compared before it is moved.
    unsafe {
        if std::slice::from_raw_parts(at as *const u8, 19) != ENTRY {
            return false;
        }
        let t = VirtualAlloc(0, 64, 0x3000, 0x40);
        if t.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(ENTRY.as_ptr(), t, 19);
        std::ptr::copy_nonoverlapping(jump(at + 19).as_ptr(), t.add(19), 14);
        TRAMPOLINE.store(t as usize, Ordering::Release);
    }
    let mut patch = [0x90u8; 19];
    patch[..14].copy_from_slice(&jump(hooked as *const () as usize));
    write(at, &patch);
    HOOKED.store(true, Ordering::Release);
    true
}

/// Puts the entry back. The trampoline stays: a call may be in it.
pub fn unhook(base: usize) {
    SOURCE.store(0, Ordering::Release);
    if HOOKED.swap(false, Ordering::AcqRel) {
        write(base + COMPOSE, &ENTRY);
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}
