//! A race in the title's own code, patched: the drain of its queues of
//! pending entries (title+0x53FEA70, called each frame by title+0x86AAD0).
//!
//! The drain gathers up to 64 queues with entries into an array on its stack,
//! then works through them while a global count of queues with entries
//! (title+0x763A938, a byte) is not zero, taking a queue that empties out of
//! the array (a `memmove` over the rest). Other threads count the byte up and
//! down with `lock inc` / `lock dec`; the drain's own count down is a plain
//! `dec`. When both touch it at once, an update is lost and the count stays
//! above the queues there are: the drain empties the array and goes on, and
//! either reads an entry that is no longer in it (a call through a stale
//! table, a fault at title+0x53FEAD3) or takes one more out of an empty array,
//! a `memmove` of -8 bytes that runs off the stack's top (a fault in
//! VCRUNTIME140's memcpy called from title+0x53FEB76). Seen while flying over
//! the map at 50-150 m/s, after 10 s to 2 min, on 2026-12-07.
//!
//! Two patches, each of the same length as the bytes it replaces:
//! - the drain's count down is made `lock dec`, as the others are (the room
//!   for the prefix from `mov dword [r12+20h], 0` written `and ..., 0`);
//! - its jump back after taking a queue out becomes `jnz`: when that left
//!   the array empty (the `dec` of its length set ZF), the drain returns
//!   (the instruction after the jump is its epilogue) instead of going round.
//!   A count left too high only makes next frame's drain gather nothing.
//!
//! `LARP_QUEUE_FIX=0` leaves the code as it is.

/// title+0x53FEB56: `mov dword [r12+20h], 0; lea rdx, [rbx+8]; mov rcx, rbx;
/// dec byte [rip+...]` (the byte at title+0x763A938).
const COUNT_DOWN: usize = 0x53F_EB56;
const COUNT_DOWN_OLD: [u8; 22] = [
    0x41, 0xC7, 0x44, 0x24, 0x20, 0x00, 0x00, 0x00, 0x00, // mov dword [r12+20h], 0
    0x48, 0x8D, 0x53, 0x08, // lea rdx, [rbx+8]
    0x48, 0x89, 0xD9, // mov rcx, rbx
    0xFE, 0x0D, 0xCC, 0xBD, 0x23, 0x02, // dec byte [rip+0x223BDCC]
];
const COUNT_DOWN_NEW: [u8; 22] = [
    0x41, 0x83, 0x64, 0x24, 0x20, 0x00, // and dword [r12+20h], 0
    0x48, 0x8D, 0x53, 0x08, // lea rdx, [rbx+8]
    0x48, 0x89, 0xD9, // mov rcx, rbx
    0xF0, 0xFE, 0x0D, 0xCE, 0xBD, 0x23, 0x02, // lock dec byte [rip+0x223BDCE] (the same byte)
    0x66, 0x90, // nop
];
/// title+0x53FEB83: `jmp short` back to the loop's test, after the array's
/// length was counted down.
const BACK: usize = 0x53F_EB83;

pub fn install(base: usize) {
    if std::env::var("LARP_QUEUE_FIX").is_ok_and(|v| v.trim() == "0") {
        tracing::info!("hook: the title's queue drain left as it is (LARP_QUEUE_FIX=0)");
        return;
    }
    // SAFETY: each patch compares the bytes it replaces first (another
    // build's code is left alone), with as many; no title code runs yet.
    let done = unsafe {
        larp_loader::patch(base + COUNT_DOWN, &COUNT_DOWN_OLD, &COUNT_DOWN_NEW)
            .and_then(|()| larp_loader::patch(base + BACK, &[0xEB, 0xAF], &[0x75, 0xAF]))
    };
    match done {
        Ok(()) => tracing::info!(
            "hook: the title's queue drain (title+0x53FEA70) counts down atomically and stops at an empty array \
             (LARP_QUEUE_FIX=0 leaves it)"
        ),
        Err(e) => tracing::warn!("hook: the title's queue drain not patched: {e}"),
    }
}
