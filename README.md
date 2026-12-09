# larp-perf

A performance- and audio-focused fork of larp, itself a modified version of
[VIctory](https://github.com/Marvisak/VIctory): a compatibility layer that
runs an Xbox Series title natively on Windows from files the user supplies.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's
developer or publisher. It never connects to the publisher's or Xbox's online
services: the layer's offline network block is kept.

## What this fork changes

The work here targets frame pacing (1% lows) in heavy scenes, VRAM pressure in
the open world, and audio (phone calls, crackle while driving). Most changes
are on by default; the rest are opt-in switches to try and compare.

### GPU and memory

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

### Streaming

- **DirectStorage queues.** Requests are served fairly, so one large read no
  longer holds up the small ones behind it.
- **Worker count.** The number of workers scales with RAM and core count (12
  on a 32 GB, 20-thread PC). `LARP_DSTORAGE_WORKERS=<n>` overrides it.

### Crashes and hitches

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
