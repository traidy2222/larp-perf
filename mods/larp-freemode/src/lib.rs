//! larp_freemode: free roam in the world, without the story's missions.
//!
//! Drop `larp_freemode.dll` in larp's mods folder (`%LOCALAPPDATA%\larp\mods`)
//! and start larp with mods on (`run-larp.ps1 -Mods`); take it out for the
//! story.
//!
//! How: the story is one script, `story000`, which the game mode runs and
//! which must stay (ended, the title loads the story again at its next
//! scene). It starts each mission as a script of its own. The opening
//! mission is what brings the world up (streaming, the camera, the world's
//! drawing), so it is let start once; once it has taken the loading screen
//! down it is asked to exit, and the story's starts of missions are refused
//! from then on. The story's mode also runs on the title's bare content
//! (lighter).
//!
//! `LARP_FREEMODE_EXIT_AFTER` (seconds) asks it to exit after a fixed time
//! instead; `mod freemode` tells what the mod did.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Mod, larp_mod};

mod markers;

larp_mod!("freemode", main);

/// The opening mission's name hash.
const OPENING_MISSION: u32 = 0x72E7_3A29;
/// Missions the story starts once the opening one is over: refused.
const MISSIONS: &[u32] = &[OPENING_MISSION];

const SCRIPT_THREAD_ITERATOR_RESET: u64 = 0x2327_97B2_C6C7_D147;
const SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID: u64 = 0x817C_8283_C31C_04E9;
const GET_HASH_OF_THREAD: u64 = 0xCA4D_7C2F_8DB3_4762;
const REQUEST_THREAD_EXIT: u64 = 0xA852_9B93_821B_9BCE;
const GET_IS_LOADING_SCREEN_ACTIVE: u64 = 0x6F9A_64F3_8E2B_40A7;

/// How long after the opening mission took the loading screen down it is
/// asked to exit: it has set up the player and the world by then, and its
/// cutscene has only just begun.
const SETTLE: Duration = Duration::from_millis(500);
/// Asked to exit this long after its start whatever the loading screen
/// does. A fixed time alone was not enough: the mission takes the loading
/// screen down about 4.4 s in when frames run well, later when they don't,
/// and asked to exit before that, it leaves the loading screen up for good
/// (2026-12-07: asked at 5.0 s, the world never came up).
const EXIT_AT_THE_LATEST: Duration = Duration::from_secs(60);

#[derive(Default)]
struct State {
    /// When the opening mission was let start.
    let_at: Option<Instant>,
    /// Whether the loading screen was seen up since then, and when it was
    /// seen down after that.
    loading_seen: bool,
    loading_down_at: Option<Instant>,
    /// Whether it was asked to exit (the world is ours from then on).
    ended: bool,
    /// Starts refused so far.
    refused: u32,
    /// When the mission markers were last hidden, and how many records and
    /// blips that took in all (`None`: not this build of the title).
    hidden_at: Option<Instant>,
    hidden: Option<(u32, u32)>,
}

static STATE: Mutex<State> = Mutex::new(State { let_at: None, loading_seen: false, loading_down_at: None, ended: false, refused: 0, hidden_at: None, hidden: Some((0, 0)) });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A fixed time to ask the opening mission to exit after, if one was set.
fn exit_after() -> Option<Duration> {
    std::env::var("LARP_FREEMODE_EXIT_AFTER").ok().and_then(|v| v.parse::<u64>().ok()).map(Duration::from_secs)
}

/// Whether the opening mission is due to be asked to exit: it has taken the
/// loading screen down (seen up, then down for [`SETTLE`]), or the fixed
/// time is up.
fn due(m: &Mod, s: &mut State) -> bool {
    let Some(at) = s.let_at.filter(|_| !s.ended) else { return false };
    if let Some(after) = exit_after() {
        return at.elapsed() >= after;
    }
    if at.elapsed() >= EXIT_AT_THE_LATEST {
        return true;
    }
    let Some(up) = m.call(GET_IS_LOADING_SCREEN_ACTIVE, &Args::new()).map(|r| r.bool()) else { return false };
    if up {
        s.loading_seen = true;
        s.loading_down_at = None;
        return false;
    }
    if !s.loading_seen {
        return false;
    }
    s.loading_down_at.get_or_insert_with(Instant::now).elapsed() >= SETTLE
}

fn main(m: Mod) {
    m.bare_content(true);
    m.on_script_start(|hash| {
        if !MISSIONS.contains(&hash) {
            return true;
        }
        let mut s = state();
        if hash == OPENING_MISSION && s.let_at.is_none() {
            s.let_at = Some(Instant::now());
            return true;
        }
        s.refused += 1;
        false
    });

    let ticker = m.clone();
    m.on_tick(move || {
        let (due, hide) = {
            let mut s = state();
            (
                due(&ticker, &mut s),
                s.ended && s.hidden.is_some() && s.hidden_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)),
            )
        };
        if hide {
            let now = markers::hide();
            let mut s = state();
            s.hidden_at = Some(Instant::now());
            match (now, s.hidden) {
                (Some((r, b)), Some((tr, tb))) => {
                    if (r, b) != (0, 0) && (tr, tb) == (0, 0) {
                        ticker.log(&format!("mission markers off the map ({r} records, {b} blips)"));
                    }
                    s.hidden = Some((tr + r, tb + b));
                }
                _ => {
                    s.hidden = None;
                    ticker.log("mission markers left on: not the build of the game this mod knows");
                }
            }
        }
        if !due {
            return;
        }
        state().ended = true;
        let threads = end_scripts(&ticker, MISSIONS);
        let ran = state().let_at.map_or(0.0, |at| at.elapsed().as_secs_f32());
        ticker.log(&format!("the opening mission asked to exit {ran:.1} s in (threads {threads:?}); free roam"));
        ticker.notify("Free mode: the story's missions are off", 4000);
    });

    let replier = m.clone();
    m.on_command("freemode", move |_| {
        let s = state();
        let now = match (s.let_at, s.ended) {
            (None, _) => "waiting for the story to start its opening mission".to_owned(),
            (Some(at), false) => match exit_after() {
                Some(after) => format!("the opening mission runs; asked to exit in {:.0} s", after.saturating_sub(at.elapsed()).as_secs_f32()),
                None => format!(
                    "the opening mission runs ({:.0} s); asked to exit once it has taken the loading screen down ({})",
                    at.elapsed().as_secs_f32(),
                    if s.loading_seen { "up now" } else { "not seen up yet" }
                ),
            },
            (Some(_), true) => "free roam: the opening mission ended".to_owned(),
        };
        let markers = match s.hidden {
            Some((r, b)) => format!("mission markers hidden ({r} records, {b} blips so far)"),
            None => "mission markers left on (unknown build)".to_owned(),
        };
        replier.reply(&format!("{now}; {} mission starts refused; {markers}; bare content on", s.refused));
    });
    m.log("on: the story's missions will be off, on the bare content");
}

/// Asks every running script whose name hash is in `names` to exit; their
/// thread ids.
fn end_scripts(m: &Mod, names: &[u32]) -> Vec<u32> {
    let mut ended = Vec::new();
    if m.call(SCRIPT_THREAD_ITERATOR_RESET, &Args::new()).is_none() {
        return ended;
    }
    for _ in 0..1024 {
        let Some(id) = m.call(SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID, &Args::new()).map(|r| r.uint()) else { break };
        if id == 0 {
            break;
        }
        let hash = m.call(GET_HASH_OF_THREAD, &Args::new().uint(id)).map_or(0, |r| r.uint());
        if names.contains(&hash) && m.call(REQUEST_THREAD_EXIT, &Args::new().uint(id)).is_some() {
            ended.push(id);
        }
    }
    ended
}
