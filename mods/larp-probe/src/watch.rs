//! Hardware watchpoints: which code touches an address (the four debug
//! registers of every thread there is now).

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What touched the watched addresses: (rip, slot, hits).
static HITS: Mutex<Vec<(u64, u32, u32)>> = Mutex::new(Vec::new());
static HANDLER: AtomicUsize = AtomicUsize::new(0);

/// x64 CONTEXT, as bytes: flags +30h, Dr0..Dr3 +48h, Dr6 +68h, Dr7 +70h, Rip +F8h.
#[repr(C, align(16))]
struct Context([u8; 1232]);

#[repr(C)]
struct ThreadEntry {
    size: u32,
    usage: u32,
    thread: u32,
    process: u32,
    rest: [u32; 3],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn AddVectoredExceptionHandler(first: u32, f: unsafe extern "system" fn(*const [usize; 2]) -> i32) -> usize;
    fn RemoveVectoredExceptionHandler(h: usize) -> u32;
    fn CreateToolhelp32Snapshot(flags: u32, process: u32) -> isize;
    fn Thread32First(snap: isize, e: *mut ThreadEntry) -> i32;
    fn Thread32Next(snap: isize, e: *mut ThreadEntry) -> i32;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> isize;
    fn SuspendThread(t: isize) -> u32;
    fn ResumeThread(t: isize) -> u32;
    fn GetThreadContext(t: isize, c: *mut Context) -> i32;
    fn SetThreadContext(t: isize, c: *const Context) -> i32;
    fn CloseHandle(h: isize) -> i32;
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcessId() -> u32;
}

unsafe extern "system" fn caught(info: *const [usize; 2]) -> i32 {
    // SAFETY: EXCEPTION_POINTERS: the record, then the context.
    unsafe {
        let (record, context) = ((*info)[0] as *const u32, (*info)[1] as *mut u8);
        if *record != 0x8000_0004 {
            return 0;
        }
        let dr6 = context.add(0x68).cast::<u64>().read_unaligned();
        if dr6 & 0xF == 0 {
            return 0;
        }
        let rip = context.add(0xF8).cast::<u64>().read_unaligned();
        let slot = dr6.trailing_zeros();
        if let Ok(mut hits) = HITS.try_lock() {
            if let Some(i) = hits.iter().position(|h| h.0 == rip && h.1 == slot) {
                hits[i].2 += 1;
            } else if hits.len() < 64 {
                hits.push((rip, slot, 1));
            }
        }
        context.add(0x68).cast::<u64>().write_unaligned(0);
        -1
    }
}

/// Sets every other thread's debug registers; `dr7` 0 clears them.
fn arm(at: [u64; 4], dr7: u64) -> u32 {
    // From a thread of its own, so that the caller's registers are set too.
    std::thread::spawn(move || arm_others(at, dr7)).join().unwrap_or(0)
}

fn arm_others(at: [u64; 4], dr7: u64) -> u32 {
    let mut done = 0;
    // SAFETY: the snapshot and thread handles are ours; each thread is
    // resumed after its registers are written.
    unsafe {
        let snap = CreateToolhelp32Snapshot(4, 0);
        let mut e = ThreadEntry { size: size_of::<ThreadEntry>() as u32, usage: 0, thread: 0, process: 0, rest: [0; 3] };
        let mut more = Thread32First(snap, &mut e);
        while more != 0 {
            if e.process == GetCurrentProcessId() && e.thread != GetCurrentThreadId() {
                let t = OpenThread(0x1A, 0, e.thread);
                if t != 0 {
                    SuspendThread(t);
                    let mut c = Context([0; 1232]);
                    c.0[0x30..0x34].copy_from_slice(&0x10_0010u32.to_le_bytes());
                    if GetThreadContext(t, &mut c) != 0 {
                        for (i, a) in at.iter().enumerate() {
                            c.0[0x48 + 8 * i..0x50 + 8 * i].copy_from_slice(&a.to_le_bytes());
                        }
                        c.0[0x68..0x70].copy_from_slice(&0u64.to_le_bytes());
                        c.0[0x70..0x78].copy_from_slice(&dr7.to_le_bytes());
                        done += u32::from(SetThreadContext(t, &c) != 0);
                    }
                    ResumeThread(t);
                    CloseHandle(t);
                }
            }
            more = Thread32Next(snap, &mut e);
        }
        CloseHandle(snap);
    }
    done
}

/// Runs `f` with every other thread suspended.
pub fn frozen(f: impl FnOnce()) {
    let mut held = Vec::with_capacity(512);
    // SAFETY: as in `arm`; every thread suspended here is resumed below.
    unsafe {
        let snap = CreateToolhelp32Snapshot(4, 0);
        let mut e = ThreadEntry { size: size_of::<ThreadEntry>() as u32, usage: 0, thread: 0, process: 0, rest: [0; 3] };
        let mut more = Thread32First(snap, &mut e);
        while more != 0 && held.len() < 512 {
            if e.process == GetCurrentProcessId() && e.thread != GetCurrentThreadId() {
                let t = OpenThread(0x1A, 0, e.thread);
                if t != 0 {
                    SuspendThread(t);
                    held.push(t);
                }
            }
            more = Thread32Next(snap, &mut e);
        }
        CloseHandle(snap);
        f();
        for t in held {
            ResumeThread(t);
            CloseHandle(t);
        }
    }
}

/// Watches 4 bytes at each address: writes only, or reads too.
pub fn start(at: &[u64], reads: bool) -> u32 {
    stop();
    HITS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    // SAFETY: the handler lives as long as the mod; `stop` removes it.
    HANDLER.store(unsafe { AddVectoredExceptionHandler(1, caught) }, Ordering::Release);
    let mut four = [0u64; 4];
    let mut dr7 = 0u64;
    for (i, a) in at.iter().take(4).enumerate() {
        four[i] = *a;
        // Local enable; length 4; on write (01) or read and write (11).
        dr7 |= 1 << (2 * i);
        dr7 |= (0b1100 | if reads { 0b11 } else { 0b01 }) << (16 + 4 * i);
    }
    arm(four, dr7)
}

pub fn stop() {
    let h = HANDLER.swap(0, Ordering::AcqRel);
    if h != 0 {
        arm([0; 4], 0);
        // SAFETY: the handle from AddVectoredExceptionHandler, once.
        unsafe { RemoveVectoredExceptionHandler(h) };
    }
}

pub fn report(base: usize) -> Vec<String> {
    let mut hits = HITS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    hits.sort_by_key(|h| std::cmp::Reverse(h.2));
    hits.iter().map(|(rip, slot, n)| format!("slot {slot}: title+{:#x} x{n}", rip.wrapping_sub(base as u64))).collect()
}
