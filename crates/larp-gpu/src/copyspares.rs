//! Host buffers for title buffers' host copies (`crate::shadow`), made ahead
//! on a thread of their own.
//!
//! A copy's buffer was made where the copy was first asked for: on a
//! thread recording a list, most often in the frame's pass over the buffer
//! views shaders pick by index (`crate::draw`). Each is a committed
//! resource, 0.5-1 ms to make and map; while the player flew over the city
//! 9-57 new copies a frame were made there, 26-31 ms of passes of 43-53 ms
//! (2026-12-07). Copies are sized in 64 KiB steps, so the same sizes come
//! again and again: for each size asked for lately a few buffers are kept
//! made, fresh (zeroed, as a committed buffer is, and no view or list ever
//! held one), and an ask takes one of them. A miss makes its buffer as
//! before, and has the thread make spares of that size.
//!
//! `LARP_COPY_SPARES=0` turns them off.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

/// Which kind of buffer: a shared one the CPU maps (`Host::shared_buffer`),
/// or one in the card's memory shaders may write (`Host::uav_buffer`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Kind {
    Shared,
    Card,
}

/// A spare: the buffer and, for a shared one, where it is mapped.
struct Spare(ID3D12Resource, usize);
// SAFETY: a D3D12 resource may be used from any thread; the mapping stands
// while the resource lives.
unsafe impl Send for Spare {}

/// The largest buffer kept spare, and the most bytes of spares.
const LARGEST: u64 = 16 << 20;
const MOST_BYTES: u64 = 192 << 20;

/// Spares kept of each size asked for: more of the small ones, which come
/// in numbers.
fn wanted(size: u64) -> usize {
    match size {
        ..=0x10_0000 => 6,
        ..=0x40_0000 => 3,
        _ => 1,
    }
}

#[derive(Default)]
struct State {
    spares: HashMap<(Kind, u64), Vec<Spare>>,
    /// Sizes asked for, with the count of asks at the last one: what the
    /// thread keeps spares of (the least asked lately let go when full).
    asked: HashMap<(Kind, u64), u64>,
    bytes: u64,
    /// Whether the thread has something to make.
    short: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();
static ASKS: AtomicU64 = AtomicU64::new(0);
/// Asks met with a spare, and asks that made their own buffer.
pub(crate) static TAKEN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_COPY_SPARES").map_or(true, |v| v.trim() != "0");
        tracing::info!(on, "host copies: spare buffers made ahead (LARP_COPY_SPARES=0 turns them off)");
        on
    })
}

/// A spare buffer of `kind` and exactly `size` bytes, if one is made; with
/// the mapping of a shared one. Either way the size is noted, so that the
/// thread keeps spares of it.
pub(crate) fn take(kind: Kind, size: u64) -> Option<(ID3D12Resource, *mut u8)> {
    if !on() || size == 0 || size > LARGEST {
        return None;
    }
    let ask = ASKS.fetch_add(1, Ordering::Relaxed);
    if ask % 2048 == 2047 {
        tracing::info!(
            met = TAKEN[0].load(Ordering::Relaxed),
            made_on_the_spot = TAKEN[1].load(Ordering::Relaxed),
            "host copies: asks met with a spare buffer so far"
        );
    }
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = state.get_or_insert_with(|| {
        start();
        State::default()
    });
    state.asked.insert((kind, size), ask);
    let spare = state.spares.get_mut(&(kind, size)).and_then(Vec::pop);
    if spare.is_some() {
        state.bytes -= size;
    }
    state.short = true;
    WAKE.notify_one();
    match spare {
        Some(Spare(buffer, data)) => {
            TAKEN[0].fetch_add(1, Ordering::Relaxed);
            Some((buffer, data as *mut u8))
        }
        None => {
            TAKEN[1].fetch_add(1, Ordering::Relaxed);
            None
        }
    }
}

/// The thread that makes the spares.
fn start() {
    let started = std::thread::Builder::new().name("larp host copy spares".into()).spawn(|| {
        loop {
            // What to make next: a size asked for that has fewer spares
            // than it wants, the most recently asked first.
            let next = {
                let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    let state = guard.get_or_insert_with(State::default);
                    let mut short: Vec<((Kind, u64), u64)> = state
                        .asked
                        .iter()
                        .filter(|(key, _)| state.spares.get(key).map_or(0, Vec::len) < wanted(key.1))
                        .map(|(&key, &at)| (key, at))
                        .collect();
                    short.sort_unstable_by_key(|&(_, at)| std::cmp::Reverse(at));
                    let pick = short.into_iter().map(|(key, _)| key).find(|key| state.bytes + key.1 <= MOST_BYTES);
                    // Full: the spares of the size asked for least lately
                    // go, if a size asked for since wants room.
                    if pick.is_none() && state.bytes > 0 {
                        let newest = state.asked.values().copied().max().unwrap_or(0);
                        let stalest = state
                            .spares
                            .iter()
                            .filter(|(_, v)| !v.is_empty())
                            .map(|(key, _)| (*key, state.asked.get(key).copied().unwrap_or(0)))
                            .min_by_key(|&(_, at)| at);
                        if let Some((key, at)) = stalest
                            && newest.saturating_sub(at) > 4096
                        {
                            let gone = state.spares.remove(&key).map_or(0, |v| v.len() as u64);
                            state.bytes -= gone * key.1;
                            state.asked.remove(&key);
                            continue;
                        }
                    }
                    if let Some(key) = pick {
                        break key;
                    }
                    state.short = false;
                    while !guard.as_ref().is_some_and(|s| s.short) {
                        guard = WAKE.wait(guard).unwrap_or_else(|e| e.into_inner());
                    }
                }
            };
            let Some(host) = crate::host::host() else { return };
            let (kind, size) = next;
            let made = match kind {
                Kind::Shared => host.shared_buffer(crate::hostmem::Pool::Copies, size).map(|(b, d)| Spare(b, d as usize)),
                // In the card's memory only where a copy of that size could
                // be placed there now (`crate::cardmem::may_place`'s bound),
                // so that spares never take the room a small card needs.
                Kind::Card if crate::cardmem::room_for_spare(size) => {
                    host.uav_buffer(crate::hostmem::Pool::Copies, size).map(|b| Spare(b, 0))
                }
                Kind::Card => None,
            };
            let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
            let state = guard.get_or_insert_with(State::default);
            match made {
                Some(spare) => {
                    state.bytes += size;
                    state.spares.entry(next).or_default().push(spare);
                }
                // No room: none of this size is asked of the thread again
                // until the next ask for it.
                None => {
                    state.asked.remove(&next);
                }
            }
        }
    });
    if let Err(e) = started {
        tracing::warn!(error = %e, "host copies: no thread for spare buffers");
    }
}
