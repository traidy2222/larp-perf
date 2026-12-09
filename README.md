# larp-perf

A performance- and audio-focused fork of larp, itself a modified version of
[VIctory](https://github.com/Marvisak/VIctory): a compatibility layer that
runs an Xbox Series title natively on Windows from files the user supplies.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's
developer or publisher. It never connects to the publisher's or Xbox's online
services: the layer's offline network block is kept.

## Install (no typing, no building)

You need: Windows 10 or 11, an NVIDIA RTX card, and your own copy of the game
(the folder with `game_scarlett_master.exe` in it).

1. **Download** `larp-perf-v1.2.2-windows-nvidia.zip` from the
   [Releases](../../releases/latest) page (on the right of this page).
2. **Extract it.** Right-click the zip, *Extract All...*, and put it anywhere
   except inside the game's folder, for example `C:\Games`. You get a
   `larp-perf` folder. Don't run anything from inside the zip.
3. **Double-click `NVIDIA-FIX-run-once.cmd`** and click *Yes* on the Windows
   prompt. It raises the driver's shader memory for larp; without it the
   opening cutscene can crash. Once per PC.
4. **Double-click `SETUP.cmd`** and pick your game folder. Once.
5. **Double-click `START.cmd`.** The first start builds the shader cache:
   **30-60 minutes** on the first screen. Leave it alone. Later starts take
   about a minute. Press Enter (or A) when it's ready.

In the game: **F10** settings, **F9** performance panel.

| Problem | Fix |
|---|---|
| "Windows protected your PC" | *More info*, then *Run anyway*. |
| The window flashes and closes | Run `START.cmd` again and read the red text: it says what's missing. |
| Picked the wrong folder | Run `SETUP.cmd` again. |
| 8 GB card or less, textures popping | Use `START-series-s.cmd` instead. |
| Starts slow again later | NVIDIA Control Panel, *Manage 3D settings*, *Shader Cache Size*: *Unlimited*. |
| It crashed | Open an issue with `logs\play.log` from the `larp-perf` folder. |

**Don't delete** `data\` (your saves) or `cache\` (the shader cache: the long
first start again). The first start writes the RTX 3080 settings below at your
screen's size; delete `data952987A\settings.ini` to get them back.

## From crashing to playable on an RTX 3080 (10 GB)

This fork was tuned on an RTX 3080 10 GB with a 20-thread Intel CPU at 1440p.
At the start the game could not get through its opening cutscene: the device
was removed every time. This is the order things were found and fixed, with
what each change measured. The switches named here are all on by default
unless said otherwise.

### 1. The cutscene crash: the driver's shader heap and an overfilled card

- **Cause.** The NVIDIA driver keeps the code of every pipeline state that is
  bound in a per-application heap of 256-byte entries, capped at 512 MB
  (2,097,152 entries). It grows only when a pipeline is bound, in steps of
  about 100k entries, and never shrinks. The title creates ~50,000 pipelines;
  past the cap the driver returns `E_INVALIDARG` and the device is removed.
  Each growth step also stalls the driver: one creation took 4.7 s.
- **Fix: release idle pipelines** (`crates/larp-gpu/src/pipeline/`). A bound
  pipeline state is released after `LARP_PSO_IDLE_S` (30) seconds idle, and
  past `LARP_PSO_HELD_MAX` (1500) held, the least recently used go, never one
  bound in the last 30 frames or 2 s. Tuning on the cutscene: 10 s idle
  rebuilt too often, 60 s with no cap crashed, a cap of 1000 thrashed (0.5
  fps), 2500 grew the heap twice (a 4.8 s frame); 1500 held.
- **Spares.** A released pipeline is made again at once, unbound, by two
  background threads, so the next bind finds it ready (`LARP_PSO_SPARE_S`,
  300 s, drops unused spares).
- **Predicted pipelines** (`LARP_PIPELINES_LISTED`). Every pipeline a draw asked
  for is listed in the cache folder; the next start keeps those as spares
  instead of releasing them after warming.
- **Blobs kept in memory** (`LARP_BLOBS_KEPT_MB`, 512). A pipeline made again
  re-read its compiled blob from disk (2.4 ms average, up to 230 ms while
  textures streamed). Kept in memory: the longest remake fell to 32 ms.
- **The lasting fix: a bigger heap.** `larp nv-profile --mb 1024` raises the
  driver's heap for `larp.exe` (see below). With the heap known to be larger,
  larp scales the held cap with it (1500 x heap / 512, so 3000 at 1024 MB):
  pipelines given back for room went from ~15,500 a run to 0, and the
  countryside's median frame from 47.5 to 33.6 ms. Also set the driver's
  **Shader Cache Size** to Unlimited: at the ~10 GB default it evicted entries
  and later starts recompiled (8+ minutes to load instead of ~50 s).

- **Second cause: the card overfilled** (`crates/larp-gpu/src/cardroom.rs`).
  Windows gives the process a share of the card whatever other programs hold:
  on the 10 GB card, with ~1.3 GB held by the desktop, a browser and the like,
  the budget stayed at 8.8-8.9 GB while only 8.3 GB were free. The card ran
  full and Windows moved allocations out and back hundreds of times a second
  in the heaviest cuts until the driver failed a submission (eight removals,
  each 90-140 s into the same cutscene). larp now reads the card-wide
  "Dedicated Usage" counter, works out what the other programs hold, and goes
  by the lower of the two budgets. Texture streaming takes its budget from the
  same figures (`LARP_STREAM_AUTO=0` to turn it off).
- **How it was found.** The device-removed data and the debug layer never said
  which call failed, so larp got tools of its own (off in larp itself;
  `run-larp.ps1` turns the breadcrumbs on, `-NoCrumbs` off):
  - `LARP_CRUMBS=1`: breadcrumbs the card writes as it reaches each pipeline,
    read back after a removal: where the card stood.
  - Each thread's last D3D12 calls (submissions, presents, pipeline and
    resource creation) logged on a removal, timed to the microsecond to line
    up with a GPU trace (`crates/larp-gpu/src/calls.rs`).
  - `LARP_UMD_CATCH=1` (`run-larp.ps1 -UmdCatch`): catches the NVIDIA driver's
    own report of a submission it failed. `LARP_UMD_EINVAL=1` stops at the
    `E_INVALIDARG` from the heap; `LARP_UMD_WATCH=1` logs the heap's entry
    count as it grows. These are what showed the 512 MB cap.
  - `LARP_LISTS_APART=1`, `LARP_PIPELINES_APART=1`: one list or pipeline per
    call, so a failure names it.

### 2. Cutscene hitches

- **Upload heaps.** The 0.6-1.45 s frames in the cutscene were a burst of
  streamed mips making the storage workers each create a 128 MiB upload heap
  at once: each creation holds the driver 85-130 ms, and every title thread's
  command-list reset waited behind it; the heaps went back within a second,
  so every burst repeated it. Now one thread makes heaps of a kind, and six
  empty upload heaps are kept (`LARP_UPLOAD_HEAPS_KEPT`). The longest cut frame
  went from 1309 to 259 ms, then to 163 ms with the blobs kept in memory.
- **Fed graphics heap written in place** (`LARP_FED_MAPPED=0` for the old path).
  The title's graphics heap is written straight into card memory the CPU maps,
  with no copy queue and no waits: 36.0 to 33.2-34.3 ms a frame in the cut,
  worst frame 226 to 173-206 ms.

### 3. Frame rate in the cutscene

- **DLSS preset E** (the CNN model) instead of M: on an RTX 30-series card the
  transformer presets cost more. Cut average and 1% lows: M 23.8 / 12.9 fps,
  K 25.0 / 14.4, E 27.1 / 15.3.
- **Reflex stays on**: off was 25.4 / 13.5 fps against 27.1 / 15.3.
- **`clzero` emulation.** The title zeroes memory with the console-only
  `clzero`; on an Intel host each one traps, and 87% of the handler was
  `VirtualQuery`. A per-thread cache of regions: 27.9 to 29.8 fps, 1% lows 16.3
  to 18.5.
- **DLSS Performance** (render scale 0.5 instead of 0.667): 26.5 to 32.7 fps,
  1% lows 17.3 to 20.1. With these the cutscene is GPU-bound (card ~96% busy).

### 4. The open world: hitches and the flight crash

- **Fast movement in the city.** The spikes were host copies of newly
  streamed buffers made inline in the frame's heap pass (0.5-1 ms each, 9-57 a
  frame). Spare buffers are now made ahead on a background thread
  (`LARP_COPY_SPARES`, 89% hit rate while flying): the pass went from 20.5 to
  12.4 ms a frame, its worst from 65 to 35 ms, flying from 17.8 to 21.3 fps.
- **Flight crash.** Flying fast over the map crashed after 10 s to 2 min. The
  cause is a race in the title's own code: its queue drain counts a shared
  byte down with a plain `dec` while other threads use `lock inc/dec`, so an
  update is lost and the loop runs on an emptied array. Two same-length
  patches (`apps/larp/src/queuefix.rs`, `LARP_QUEUE_FIX=0` to leave it) make
  the count atomic and stop at an empty array: 12 minutes of flight, no crash.
- **Card memory.** 128 MiB heaps on the card held 440-860 MB free inside them;
  32 MiB heaps, each kept to one pool's pieces (`LARP_CARD_HEAP_MB`,
  `LARP_HEAPS_BY_POOL`), 230-630 MB. On a 10 GB card that is texture budget.
- **Driver background compiling off** (`LARP_DRIVER_BACKGROUND=on` to keep it).
  The driver's ten "D3D Background Thread"s recompiled shaders for minutes,
  on the cores the title's threads need. Downtown this measured no fps change
  by itself; it frees those cores for whatever else runs (a stream encoder).

### 5. What limits it now

In the open world the card is only 60-70% busy: it waits 15-20 ms a frame for
the title to submit. The limit is the CPU, the title's own threads plus larp's
per-draw translation. Barrier drains are not the cost (removing them changed
the card's busy time by nothing), and draw count is not either (halving it left
the frame rate where it was). Lowering graphics settings gains little there;
other programs taking cores matter more: in one profile larp's threads waited
for a free core a third of the time.

v1.2.1 profile (Tracy fine zones, 60 s at one open-world spot, about 9,000 draws a
frame): the card is busy about 34 ms of a 41 ms frame, so the card alone sets a
floor near 30 fps there. One title render phase (recording, no graphics work in
it) takes about 15 ms a frame on one of the title's own worker threads while the
others wait, and larp has no zone inside it. Lowering lighting and volumetric
quality did not change the frame time, pinning the title's threads to other cores
did not either, and trimming larp's per-draw CPU cost (0.62 to 0.41 ms per 1,000
draws) did not move the frame rate. Cutting shader work on the card is the open
lever.

### 6. The settings it ended with

`presets/rtx3080.ini` (see [RTX 3080 settings](#rtx-3080-settings)): 1440p
output, DLSS Performance with the title's render scale at 3/4, sharpening 0.2,
Reflex on, a 60 fps cap, motion blur off, shadows, grass and detail distance a
step down. FSR frame generation (DLSS's needs an RTX 40-series) is left off:
it breaks the game's UI.

## What this fork changes

The work here targets frame pacing (1% lows) in heavy scenes, VRAM pressure in
the open world, and audio (phone calls, crackle while driving). Most changes
are on by default; the rest are opt-in switches to try and compare.

### GPU and memory

- **Frame generation start** (v1.2.2): `START-framegen.cmd` in the package starts with
  FSR frame generation 2x (`LARP_FRAME_GENERATION=2x`, `LARP_FRAME_GENERATOR=fsr`);
  the interface is drawn after the generated picture since v1.2. The real frame
  rate is unchanged; about twice as many pictures are shown.


- **v1.2.1 CPU trims** (official PRs #2256, #2252, #2416, #1733, #2165, ported):
  the background archive and audio decoder threads are kept on the slower cores
  of Intel hybrid CPUs; per-draw table lookups, pipeline-bind bookkeeping and
  the read path of the descriptor shadow do less work. No measurable frame rate
  change in the open world; no shader cache change.
- **Residency for pooled targets** (official PR #3288, open upstream): the alias
  pool and the render-target heap pool get the same Critical or Elevated
  priorities as committed targets. It matters only when the card's memory fills.

- **Residency priorities** (`crates/larp-gpu/src/residency.rs`). Render
  targets and per-frame heaps are marked Critical or Elevated, and streamed
  data is marked Low with `SetResidencyPriority`, so under VRAM pressure the
  driver pages out the right things first. On by default;
  `LARP_RESIDENCY_PRIORITY=0` turns it off.
- **Kept-mip budget.** Every kept mip level counts against the card budget.
  The optional `LARP_KEPT_MIPS_MB=<MiB>` caps them so they cannot crowd out
  the rest of VRAM.
- **Host-memory floor.** Upload memory stops growing once free system RAM
  falls below `LARP_HOST_RAM_FLOOR_MB` (768 by default).
- **Snapshot pool cap.** The snapshot pool is capped at 64 MiB.
- **Shadow sweep and barriers.** The shadow sweep no longer waits for the GPU
  to settle, and ray-tracing UAV barriers are placed only where needed.
- **Copy fence.** The copy queue's fence is signalled as soon as its work is
  submitted.
- **Leaks.** Several resource leaks are fixed.
- **Pipeline states.**
  - One-time pipelines are never dropped by the wait budget.
  - Quad variants are skipped instead of waited on.
  - Idle pipeline states are released after `LARP_PSO_IDLE_S` seconds (30 by
    default), and at most `LARP_PSO_HELD_MAX` (1500) are held at once.
  - These limits keep the NVIDIA driver's 512 MB per-app shader heap from
    running out, which used to crash the opening cutscene with
    device-removed.
  - The optional `LARP_PIPELINE_WAIT_MS=<ms>` caps how long a draw waits for
    a pipeline that is still compiling.
- **DLSS preset E by default** (the CNN model). On an RTX 30-series card it
  costs less than the transformer presets. `LARP_DLSS_PRESET` picks another.
  `run-larp.ps1` uses DLSS Performance (`LARP_UPSCALER_SCALE=0.5`).
- **Console instructions.** The title zeroes memory with a loop of the
  console-only `clzero` instruction. That loop is now recognised and run as a
  whole instead of trapping once per cache line.

### Shaders

- **Loop exits and join edges** in the DXIL translator:
  - Cleaner loop exits and fewer registers live across branches, which
    lowers register pressure.
  - On by default; `LARP_LOOP_EXIT=0` and `LARP_JOIN_EDGES=0` turn them off.
  - Changing them, or any translator source, invalidates the shader cache.
    Expect one long recompile on the next start.
- The shader cache key takes wave32 hosts into account.
- **Blocky water fixed** (two causes):
  - SSR reflections no longer resolve in 4x4 squares: a reciprocal that feeds
    a rounding is now rounded the way the card does it (official PR #3251).
  - The missing water compute shader (`1aa247ed3653b616`) is replaced
    (`shaders/replace`).
  - Both change the translator, so v1.1 rebuilds the shader cache once on the
    first start (about 30 to 60 minutes).
- **Black and flashing objects on NVIDIA** (official PR #2811): the pixel
  programs of mesh-shader pipelines read stale user data on NVIDIA cards, so
  objects could draw black, grey or flicker. Every graphics-stage user-data
  read now adds a host-zeroed dword that keeps the read live. NVIDIA hosts only.
- **Blocky tiled shadows** (official PR #432): the tiled shadow programs now
  translate exactly on 32-lane hosts.
- v1.2 changes the translator again, so the first start after updating from
  v1.1 rebuilds the shader cache once (about 25 to 45 minutes on the test PC).

### Audio

- **Phone calls.** The audio decoder's Opus and PCM conversion commands are
  implemented, so phone conversations play.
- **XMA overlap carry.** It is kept between packets, under a marker, so
  decoded streams no longer click at packet edges.
- **Mixer and XMA decoding run apart.** A slow decode no longer stalls the
  mixer. That stall was the main source of crackle while driving.
- **Decoder priority.** The decoder thread runs at raised priority
  (`LARP_XMA_PRIORITY`, 2 by default).
- **Audio lock.** The optional `LARP_AUDIO_LOCK=1` serializes the voice
  updates.
- **APU heap overflow.** A heap overflow in the APU is fixed.
- **TVs, phone calls and reverb** (`crates/larp-hle/src/modules/dsp/convolve.rs`).
  The audio DSP's convolution is computed on the CPU (ported from the VIctory
  fork's audio work), so those effects play. `LARP_DSP_CONVOLVE=0` skips it.
  - Its output is scaled by 2 (`LARP_DSP_GAIN`): at the textbook scale TVs
    and calls were quiet next to the rest of the mix.
  - Fades ramp across each block (`LARP_DSP_RAMP=0` to not): a fade jumped at
    every block's edge, a click each block while a TV, call or reverb faded.

### Streaming

- **Archive reads on one file handle per worker** (official PR #3951): the
  DirectStorage workers no longer share a handle, which shortens loading.
- **DirectStorage queues.** Requests are served fairly, so one large read no
  longer holds up the small ones behind it.
- **Worker count.** The number of workers scales with RAM and core count (12
  on a 32 GB, 20-thread PC). `LARP_DSTORAGE_WORKERS=<n>` overrides it.

### Camera and view

- **Object detail distance holds** (official PR #1937): the title sets its
  world LOD scale back to 1.0 about 40 seconds into a run and ignored a
  `lod_scale` set in the settings; it is now put back every frame.
- **Frame generation no longer interpolates the UI** (official commit
  0739949c): before the interface is drawn over the picture, the picture is
  copied and handed to FSR frame generation as its HUD-less input, so the
  minimap and HUD stay sharp instead of doubling. `LARP_FG_HUDLESS=0` turns the
  capture off. Frame generation is still opt-in (`-FrameGen`); with Windows HDR
  on the capture does not apply and the HUD can still ghost.
- **Texture sharpness under upscaling** (official PR #2018, still open
  upstream, opt-in): `LARP_MIP_BIAS=auto`, `auto-soft` or a number adds a
  sampler mip bias while DLSS or FSR is active. Off by default.
- **First person** (`crates/larp-hle/src/firstperson.rs`, official PR #86).
  Press **F7**, or use the Picture page of the F10 menu, to see through the
  character's eyes on foot and driving. `LARP_FIRST_PERSON=1` starts with it on.
- **Camera turn limit lifted** (official PR #3362): fast camera turns no
  longer smear or tear. `LARP_TURN_LIMIT=1` leaves the title's limit alone.

### Crashes and hitches

- **Fixes ported from the official main line** (all of them small, and each one
  checked against our tree):
  - A crash after about 30 minutes of play, "index out of bounds" while
    building a descriptor table (#3844).
  - A draw with a vertex range past 4 billion could read a tiny span (#3546).
  - A reallocated big block's bookkeeping entry is dropped before the block
    moves (#2537).
  - Sampler records in a heap of views become null views (#3196), packed ray
    tracing index buffers are sized from every block record (#2282), enhanced
    barrier scopes are normalised (#2389), and a DRED page fault is read as a
    sign-extended address (#2484).
  - Loader and file hardening: static TLS reach (#2476), PE section ranges
    (#3180), import library parsing (#2325), replay TLS slots (#2274),
    UNC media URLs (#2310), `..` in paths (#2317), `LARP_STACKS` times (#3250).
  - Less work in the submit path: fixed-function state deduplicated (#1557),
    copy-back sources deduplicated (#2226).

- **Flight crash** (`apps/larp/src/queuefix.rs`). A race in the title's own
  queue drain (a plain `dec` of a count other threads change with `lock`)
  crashed flights over the map after 10 s to 2 min. Two same-length patches
  make it atomic and stop at an empty array: 12 min of flight with no crash.
  `LARP_QUEUE_FIX=0` leaves the code as it is.
- **Fast movement in the city** (`crates/larp-gpu/src/copyspares.rs`). Host
  copies made inline in the frame's heap pass are made ahead instead: the
  worst frames flying went from 20.5 to 12.4 ms. `LARP_COPY_SPARES=0` turns it off.
- **Driver background compiling off.** The driver's "D3D Background Thread"s
  recompiled shaders for minutes, on the cores the title's threads wait for.
  `LARP_DRIVER_BACKGROUND=on` leaves it to the runtime.
- **Upload heaps kept.** Making a 128 MiB upload heap holds the driver up
  85-130 ms; six are kept spare (`LARP_UPLOAD_HEAPS_KEPT`).
- **Smaller card heaps, one pool each.** 32 MiB heaps on the card, each holding
  one pool's pieces: 440-860 MB free inside 128 MiB heaps became 230-630 MB on
  a 10 GB card. `LARP_CARD_HEAP_MB`, `LARP_HEAPS_BY_POOL=0`.

### Live control, settings and mods

- **Live control** (`crates/larp-hle/src/control.rs`). With
  `LARP_CONTROL=<file>` (`run-larp.ps1` always sets it), a running game takes
  commands appended to a file: settings, screenshots, memory and stack
  reports, pad input, mod calls. Answers go to the log.
- **`larp-mcp`** (`apps/larp-mcp`): an MCP server over that file, so an AI
  agent can watch and drive a run (status, log, settings, screenshots,
  frame times).
- **Settings changed live.** The F10 settings can be changed while the game
  runs, and saved and restored as named snapshots. A setting given by an
  environment variable is pinned unless `LARP_SETTINGS_UNPIN=1`.
- **Mods** (`crates/larp-mod-api`). DLLs in `%LOCALAPPDATA%\larp\mods` are
  loaded at start and reloaded within seconds when one is copied in or
  removed (`LARP_MODS`, `LARP_MODS_WATCH`). The API gives:
  - typed calls for every native in this build (~6,800, about 1,800 named);
  - menus, text panels, typed text and saved values;
  - native calls run through a guard, so a bad argument fails the call
    instead of crashing the game (`apps/larp/src/guard.rs`).
- **Script tools.** `LARP_SCRIPT_HOOK=1` hooks the natives scripts call:
  `LARP_SCRIPT_TRACE` logs them, and `LARP_SCRIPT_BLOCK` or `mod block` turns
  one off live.
- **Mods included:** `larp-freemode` (straight into free roam from a save: the
  story's scripts stop once the world is up), `example-trainer`, and
  `larp-probe` (a live reverse-engineering tool; nothing in it is guarded).

### NVIDIA shader heap: `larp nv-profile`

The NVIDIA driver gives each application 512 MB for compiled shader code by
default, and this title's ~50,000 pipelines outgrow it. `larp nv-profile`
writes a driver profile for `larp.exe` that raises the heap. It uses NVAPI
from the installed driver; nothing is downloaded.

```powershell
larp.exe nv-profile               # show the current heap size (no admin needed)
larp.exe nv-profile --mb 1024     # raise it (admin): 1024 for 8-10 GB cards, 2048 for 12 GB+
larp.exe nv-profile --remove      # take the profile away (admin)
```

Also set **Shader Cache Size** to *Unlimited* in the NVIDIA Control Panel.
The default cache of about 10 GB is too small for this title, so entries get
evicted and later starts recompile.

## RTX 3080 settings

`presets/rtx3080.ini` is the F10 settings file tuning on an RTX 3080 10 GB found
best for playing and streaming at 1440p: DLSS Performance, the title's render
scale 3/4, sharpening 0.2, Reflex on, a 60 fps cap, motion blur off, and sun,
local, grass and see-through shadows, grass and object detail distance a step
below the title's. `run-larp.ps1` puts it in place on a first start (no settings
file yet); `run-larp.ps1 -Preset3080` puts it over an existing one (kept as
`settings.ini.before-preset`). Frame generation stays off: FSR's (DLSS's needs an
RTX 40-series) breaks the game's UI. `-FrameGen` turns it on.

On such a PC the open world is CPU-bound (the card 60-70% busy): lowering
graphics settings further gains little; closing other programs does more.

## Credits

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors is the base of everything here. It is licensed
  GPL-3.0-or-later, and so is this fork.
- **[XCL](https://github.com/ivall/xcl)** by ivall and its contributors
  (GPL-2.0-only) was used as a reference for how the same title behaves under
  another layer. Fixes inspired by it were written anew in VIctory's code.
- Several of the changes above were ported from other GPL forks of the same
  layer and adapted to this tree:
  - **The community larp fork:** residency priorities, mip budgets, the XMA
    carry marker, the pipeline wait budget, the leak fixes, DirectStorage
    fairness, and `nv-profile` (originally by Darner).
  - **ReVictory-RDNA3:** phone-call audio, the decoupled mixer, and the
    loop-exit and join-edge translator changes.
  - **CNF-Larp:** phone-call audio.

  Thanks to their authors.

## Building

Requirements:

- Windows 10/11 x64
- Rust (the version is pinned in `rust-toolchain.toml`)
- A C++17 compiler
- `dxc`: the one `DXC` names, else the newest in the Windows Kits, else `dxc`
  on the path

```powershell
cargo build --release -p larp
target\release\larp.exe run <game dir>\<the title's exe> --execute
```

`run-larp.ps1` starts larp with the settings used for testing: DLSS
Performance, preset E and Reflex on.

The first start translates and compiles every pipeline, which takes a long
time. Later starts use the shader cache.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
