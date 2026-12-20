# FileCast Architecture

> **Status:** Design blueprint (pre-implementation). All crate names, protocols, and paths below describe the planned system.

FileCast is a Linux-first, offline, drag-to-donut file converter written in Rust. Its primary engineering constraint is **< 10 MB idle RSS** (targeting **1.5–3 MB**) while opening the radial donut menu instantaneously and scaling over time toward parity with [Filee](https://github.com/KnifeLemon/Filee)'s 270+ formats.

---

## 1. Core Architectural Principle

**Never link a GPU context or heavy UI toolkit into the always-on process.**

A Vulkan, OpenGL, EGL, `wgpu`, GTK, Qt, or Skia runtime alone typically holds **25–150 MB** of resident memory (driver buffers, shader caches, Mesa allocations, font/theme heaps) even when no window is visible. Similarly, running heavy image/PDF/video decoding inside the daemon permanently fragments and bloats its heap.

FileCast solves both problems by splitting responsibilities into small, focused processes:

```mermaid
flowchart LR
    subgraph Idle["Always-On (~1.5–3 MB RSS)"]
        D["filecastd\n(event loop + job scheduler)"]
        IPC["Unix socket\n$XDG_RUNTIME_DIR/filecast.sock"]
        Tray["D-Bus StatusNotifierItem\n(pure zbus, no GTK)"]
        Watch["inotify watch folders"]
        Trig["Trigger adapter\n(evdev/libinput, X11, portal, ext)"]
        D --- IPC
        D --- Tray
        D --- Watch
        D --- Trig
    end

    subgraph OnDemand["On-Demand (0 MB When Idle)"]
        Donut["filecast-donut\n(tiny-skia + wl_shm / x11rb\n~4–8 MB peak)"]
        Worker["filecast-worker / filecast CLI\n(exits after job)"]
        Settings["filecast-settings\n(future separate GUI)"]
    end

    Ext["Optional external engines\nffmpeg, magick, 7z, libreoffice,\npandoc, ghostscript, calibre, tesseract"]

    Trig -- "gesture / shortcut" --> D
    D -- "spawn / message" --> Donut
    Donut -- "chosen preset + files" --> IPC
    D -- "spawn job" --> Worker
    Worker -- "optional exec" --> Ext
    CLI["filecast CLI / Dolphin / Yazi"] --> IPC
    D -- "progress events" --> Donut
```

### Memory Budget

| Process | Lifecycle | Target RSS | Design Reason |
|---|---|---|---|
| `filecastd` | Always running | **1.5–3 MB** | Pure Rust, single-thread event loop, no GUI/GPU libs, no image/PDF codecs linked |
| `filecast-donut` | Only while open | **4–8 MB peak** | CPU-rendered 400×400 ARGB shared-memory buffer (**640 KB**) via `tiny-skia` + `fontdue` |
| `filecast-worker` | Per conversion batch | Task-dependent | Process exit returns 100% of allocated heap to the OS immediately |
| `filecast-settings` | Only while open | **0 MB idle** | Separate binary; never linked into `filecastd` |
| External engines | Only when invoked | **0 MB idle** | Discovered on `$PATH` / engine dir and spawned on demand |

---

## 2. Workspace Layout & Dependency Boundaries

Strict crate separation guarantees `filecastd` never accidentally pulls in rendering, codec, or GUI dependencies.

```text
filecast/
├── Cargo.toml                  # workspace + release profile (LTO, strip, panic=abort where safe)
├── crates/
│   ├── filecast-core/          # pure library: formats, magic bytes, Dijkstra planner, presets, profiles, output resolver, donut math
│   ├── filecast-engines/       # Converter trait, built-in Rust engines, external engine adapters
│   ├── filecast-platform/      # Linux specifics: XDG dirs, freedesktop Trash, IPC framing, D-Bus tray, compositor detection
│   ├── filecast-donut/         # CPU-rendered radial menu binary (Wayland wl_shm + X11 x11rb)
│   ├── filecast-cli/           # CLI + worker entrypoint (`convert`, `routes`, `engines`, `show`, `watch`, `worker`)
│   └── filecastd/              # tiny idle daemon (socket IPC, triggers, watch folders, tray, scheduler)
├── integrations/
│   ├── kde/                    # KWin 6 placement script + Dolphin ServiceMenu (.desktop)
│   ├── gnome/                  # GNOME Shell pointer extension (future)
│   ├── hyprland/               # window rule snippet (future)
│   ├── yazi/                   # Yazi plugin (future)
│   └── systemd/                # user service unit (filecastd.service)
└── config/
    └── default.toml            # built-in donut profiles & presets (compiled in as fallback)
```

### Dependency Rules
- `filecast-core` has **zero OS/GUI/subprocess dependencies** (100% unit-testable).
- `filecastd` depends **only** on `filecast-core` (metadata/profiles/config) and `filecast-platform`. It must **not** depend on `filecast-engines` codec crates or `tiny-skia`.
- `filecast-donut` depends on `filecast-core` (`donut_math`, profiles) and rendering/display crates (`tiny-skia`, `fontdue`, `wayland-client`, `x11rb`). It never runs conversions itself.
- `filecast-cli` hosts both the user-facing CLI and the hidden `worker` subcommand so users only install two main binaries (`filecastd`, `filecast`, plus `filecast-donut`).

---

## 3. Core Domain Design (`filecast-core`)

Inspired by the cleanest parts of Filee's `Filee.Core`:

### 3.1 Format Registry & Detection
- Static table of `FileFormat` entries: `id`, `display_name`, `category`, `extensions`, `writable`.
- Categories match Filee's taxonomy: `Image`, `Vector`, `Pdf`, `Document`, `Spreadsheet`, `Presentation`, `Hwp`, `Text`, `Ebook`, `Video`, `Audio`, `Subtitle`, `Archive`, `Cad`, `Font`, `Data`, `Model3D`, `Geo`.
- **Two-stage detection**:
  1. Magic-byte sniffing (file signature) for known binary headers so misnamed or extensionless files still route correctly (e.g., WebP saved as `.jpg`).
  2. Extension lookup fallback, plus archive/container peeking where needed.

### 3.2 Weighted Conversion Graph & Route Planner
Converters declare directed `ConversionEdge`s rather than hardcoding every pair:

```rust
pub struct ConversionEdge {
    pub from: FormatId,
    pub to: FormatId,
    pub cost: u16,
    pub flags: EdgeFlags, // DIRECT_ONLY, IMAGE_SOURCES_ONLY, FRAME_SEQUENCE, METADATA_ONLY, OCR, ...
}
```

- **Algorithm:** Dijkstra's shortest path with a hard cap of **`MAX_STEPS = 3`** (longer chains are almost always slow and lossy).
- **Engine priority:** adds a small penalty (`0..9`) per step based on user preference, breaking ties without forcing longer routes.
- **Special constraints:**
  - `DIRECT_ONLY`: edge may only be used as a 1-hop route (never an intermediate step).
  - `IMAGE_SOURCES_ONLY`: prevents nonsensical chains (e.g., tracing only starts from raster images).
  - `METADATA_ONLY`: must be a single self-edge (`fmt -> fmt`) so metadata edits never re-encode media.
  - Envelopes (e.g., signed `.p7m`): unwrapped first, then planned from the inner format.
- Adding a new converter automatically unlocks new multi-hop routes without modifying the planner.

### 3.3 Profiles, Presets & Two-Face Donuts
- **Preset:** target format + options (quality, resize/DPI, video codec/speed, output rule) or an interactive action/combine action (merge PDF, pack ZIP, etc.).
- **Toolbar Profile:** matches a set of extensions/categories (normal profile when every dragged file matches; mixed-selection profile when files span multiple types).
- Each profile has **two faces**: `front_presets` and `back_presets`. Pressing `Tab` or turning the mouse wheel flips the ring to secondary formats and tools.
- **Group slices:** a single slice can fan out up to 6 actions (no nested groups).

### 3.4 Output Path Resolution & Safety
- Supports naming templates (`{name}`, `{ext}`, `{date}`), fixed/relative subfolders, and conflict policies (`rename`, `skip`, `overwrite`).
- **Source protection:** never overwrites the input file directly while converting.
- **Replace original (opt-in):** writes to a temporary sibling file → moves the original to the freedesktop Trash (never hard-deletes) → atomically renames the new file into place. If trashing fails, both files remain untouched with an error notice.
- **Job cleanup:** each job reserves its output paths. On failure or cancellation, only paths uniquely created by that job are deleted, and empty folders created by the job are removed.

### 3.5 Pure Donut Geometry (`donut_math`)
- Inner/outer radii, slice arc computation, gap padding, label placement, hub cancel zone, group fan-out geometry, and `(x, y) → SliceHit` hit-testing.
- Kept completely independent of Wayland/X11/`tiny-skia` so edge cases are unit-tested without a display server.

---

## 4. Conversion Engine Strategy (`filecast-engines`)

Every converter implements a single trait:

```rust
pub trait Converter: Send + Sync {
    fn id(&self) -> &'static str;
    fn is_available(&self) -> bool;
    fn edges(&self) -> &[ConversionEdge];
    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConvertError>;
}
```

### Tiered Format Strategy (Path to 270+ Formats)

| Tier | Description | Examples | Idle Cost |
|---|---|---|---|
| **Tier 1 — Built-in Rust** | Compiled into `filecast-worker` / CLI; fast, offline, zero extra installs | Images (`image`, `webp`, `ravif`, `jxl-oxide`), SVG (`resvg`/`usvg` + `tiny-skia`), Archives (`zip`, `tar`, `flate2`, `zstd`, `bzip2`, `xz2`), Data (`serde_json`, `serde_yaml`, `toml`, `csv`, `quick-xml`), Text (`pulldown-cmark`, later `typst`), basic PDF (`lopdf`/`pdf-writer`) | **0 MB** in `filecastd` |
| **Tier 2 — External Engines** | Discovered on `$PATH` or managed in `~/.local/share/filecast/engines/`; spawned per job | `ffmpeg` (video/audio/GIF), `magick` / `vips` (HEIC, PSD, RAW, OpenEXR, DICOM), `7z` (7Z, RAR, ISO, CAB, DMG), `libreoffice` (Office/ODF/RTF/Keynote/Pages), `pandoc` (markup/LaTeX/DOCX/EPUB), `ghostscript` (PDF/A, EPS/PS, compress), `calibre` (e-books), `tesseract` (OCR), `rhwp` (HWP/HWPX) | **0 MB** when unused |
| **Tier 3 — Specialized Readers** | Added incrementally as pure Rust modules or tiny helper tools | Subtitles, MIDI, fonts, CAD (DXF/DWG), 3D (glTF/STL/OBJ/PLY), geospatial (GeoJSON/KML/GPX/Shapefile), palettes, email (EML/MSG) | **0 MB** in `filecastd` |

Each engine declares a **concurrency limit** (e.g., `ffmpeg`: 1–2, `image`: CPU cores, `libreoffice`: 1 serialized instance) enforced by `filecastd`'s scheduler.

---

## 5. Donut Menu Overlay (`filecast-donut`)

- **Rendering:** CPU-only with `tiny-skia` into a single premultiplied ARGB buffer (`400×400×4` bytes ≈ **640 KB**, scaled cleanly for HiDPI). Text uses `fontdue` (or `ab_glyph`) with a single compact UI font (loaded on demand or embedded subset).
- **No child widgets:** the entire ring, slice borders, labels, icons, group chevrons, center hub hint, hover glow, and progress ring are painted directly into the buffer.
- **Animation:** lightweight spring interpolation for open/hover/flip (horizontal flip curve swapping faces edge-on at 50% so hit-testing always matches the visible face). Respects `reduce_motion = true`.
- **Two interaction modes:**
  1. **Drag mode:** opens *before* files are known; first drag-enter delivers URIs (`text/uri-list`, later `text/x-moz-url` for browser drags). Release on a slice selects the preset; release in the hub or outside cancels.
  2. **Click/selection mode:** opens with pre-supplied paths (from Dolphin ServiceMenu, hotkey, CLI, or Yazi); clicking a slice triggers conversion.
- **Display backends:**
  - **Wayland:** `wayland-client` + `zwlr_layer_shell_v1` (where supported) / `xdg_shell` + `wl_shm` + `wl_data_device` for drag-and-drop.
  - **X11 / XWayland:** `x11rb` override-redirect transparent window (32-bit ARGB visual) + XDND protocol.

---

## 6. Linux Desktop Integration & Global Triggers

Wayland intentionally forbids applications from sniffing global input or placing windows at arbitrary cursor coordinates. FileCast uses a clean `TriggerBackend` + placement strategy per desktop:

| Environment | Global Drag Gesture | Donut Positioning | Extra Permission Needed |
|---|---|---|---|
| **KDE Plasma 6 (Wayland)** | `evdev`/`libinput` gesture state machine (modifier + drag threshold + late-modifier support) | Tiny KWin 6 script matching window class/title → centers on `workspace.cursorPos`, pins to current Activity & desktop, sets `keepAbove` | `input` group *(opt-in)* |
| **X11 / XWayland** | XInput2 / XRecord listener | Native override-redirect window at cursor | None |
| **GNOME (Wayland)** *(planned)* | Companion GNOME Shell extension over `$XDG_RUNTIME_DIR/filecast-gnome/pointer.sock` | Extension places menu once per open | None (no `input` group) |
| **Hyprland** *(planned)* | `evdev`/`libinput` or compositor bind | Window rule (`move cursor_x cursor_y`, `float`, no border/shadow/blur) | `input` group for drag |
| **Universal Fallbacks** | Dolphin ServiceMenu, Nautilus script, Thunar action, Yazi plugin, `xdg-desktop-portal` GlobalShortcuts, CLI | Compositor default / KWin script | None |

### Gesture State Machine
- Tracks modifier state (`Ctrl`, `Shift`, `Alt`, or combo), button down, drag distance past threshold, and optional `allow_late_modifier`.
- Respects pause toggle, lock-screen state (resets stuck modifiers on unlock), and excluded apps (where compositor reports active window).
- On X11/KDE drag mode, listens for `Tab` / wheel flips without stealing focus from the file manager's drag operation.

---

## 7. Daemon, IPC & Security (`filecastd`, `filecast-platform`)

- **Event loop:** lightweight single-threaded readiness loop (`calloop` or `polling` — **not** a multi-threaded Tokio pool, avoiding idle thread stacks and runtime overhead).
- **Single instance:** lock file at `$XDG_RUNTIME_DIR/filecast.lock`.
- **IPC socket:** newline-delimited JSON messages over Unix domain socket `$XDG_RUNTIME_DIR/filecast.sock` (mode `0600`):
  - `ShowDonut { files, face, anchor }`
  - `StartJob { files, preset_id, source }`
  - `CancelJob { job_id }`
  - `JobProgress { job_id, fraction, completed, total, status }`
  - `TogglePause`, `ReloadConfig`, `Ping`, `Shutdown`
- **System tray:** pure D-Bus `StatusNotifierItem` via `zbus` (no GTK/AppIndicator dependency). Menu: *Pause / Resume*, *Reload Config*, *Open Config*, *Quit*.
- **Work directory:** `~/.cache/filecast/` with mode **`0700`** (avoiding world-readable `/tmp`). Stale temp folders older than 24h are cleaned on startup.
- **Browser drops (later phase):** downloads enforce http/https only, redirect cap (5, no HTTPS→HTTP downgrade), size/timeout caps, magic-byte extension checking, executable blocking, and default local-network/loopback blocking (SSRF guard).
- **Watch folders:** Linux `inotify` (via `notify` crate or direct `inotify`), with debounce until file writes settle before spawning a worker.

---

## 8. Configuration & Future Settings UI

To stay under 10 MB idle without blocking early development on UI boilerplate:

- **Now (v0.1–v0.3):** all settings, donut profiles, presets, engine priority, triggers, and watch folders live in one readable config file: `~/.config/filecast/config.toml` (with compiled-in defaults if missing). `filecastd` reloads it on command or file change.
- **Later:** a separate graphical app (`filecast-settings`) will read and write the exact same `config.toml`. Because it is its own program that exits when closed, it adds **0 MB** to background memory usage.

---

## 9. Phased Implementation Roadmap

### Phase 1 — Core & CLI Foundation
- Set up Cargo workspace (`filecast-core`, `filecast-engines`, `filecast-cli`).
- Format registry, magic-byte sniffing, Dijkstra `RoutePlanner`, presets/profiles, `OutputPathResolver`, `donut_math`, TOML config loader.
- Tier 1 converters: images (`image` + `webp`), SVG (`resvg`), archives (`zip`, `tar.*`), data (`json`/`yaml`/`toml`/`csv`/`xml`), Markdown → HTML, basic PDF ops.
- Tier 2 initial adapters: `ffmpeg`, `magick`, `7z`.
- CLI commands: `convert`, `routes`, `engines`, `worker`.

### Phase 2 — Donut Menu Overlay (`filecast-donut`)
- `tiny-skia` + `fontdue` renderer with front/back flip, hover highlight, group fan-out, and progress ring.
- Wayland backend (`wl_shm` + `wlr-layer-shell`/`xdg_shell` + `wl_data_device` drop).
- X11 backend (`x11rb` + XDND drop).

### Phase 3 — Daemon & KDE Plasma 6 Donut Experience
- `filecastd` event loop, Unix socket IPC, single-instance lock, pure D-Bus tray icon, worker spawning & job queue.
- KDE KWin 6 script (cursor centering, active Activity/desktop, `keepAbove`).
- `evdev`/`libinput` Ctrl+drag trigger (plus opt-in docs for `input` group) and Dolphin ServiceMenu fallback.
- Verify idle RSS **< 10 MB** and trigger latency **< 15 ms**.

### Phase 4 — Broaden Format Parity & Reliability
- Expand Tier 2 adapters: `libreoffice`, `pandoc`, `ghostscript`, `calibre`, `tesseract`, `rhwp`.
- Add watch folders (`inotify`), bounded conversion history, and browser drag drops (with local-network safety guard).
- Add X11 global gesture trigger (XInput2/XRecord).

### Phase 5 — Ecosystem & Settings UI
- GNOME Shell pointer extension, Hyprland rule, Yazi plugin, systemd user service, packaging (`.deb`, Arch `PKGBUILD`).
- Separate on-demand `filecast-settings` GUI binary editing `config.toml`.
- Expand Tier 3 formats toward full parity with Filee's 270+ format matrix.

---

## 10. Verification & Performance Gates

### Automated Tests
- `cargo test --workspace` covering:
  - Format detection & magic-byte sniffing.
  - Dijkstra shortest/cheapest path, `MAX_STEPS = 3`, `DIRECT_ONLY`, `IMAGE_SOURCES_ONLY`, `METADATA_ONLY`, engine priority tie-breaking.
  - Output path collision handling, never-overwrite-source invariant, atomic trash-replace semantics.
  - Donut geometry hit-testing, hub cancel zone, face-flip consistency.
  - Round-trip engine tests on small fixtures.

### Memory & Latency Benchmarks
- **Idle daemon RSS:** verify `VmRSS` / `Pss` via `/proc/$(pidof filecastd)/status` and `smem -k -P filecast` is **< 10 MB** (target **1.5–3 MB**).
- **Post-load memory stability:** after 20+ large conversions (4K images + video transcode), `filecastd` RSS must remain within **±1 MB** of idle baseline.
- **Donut menu peak RSS & latency:** verify peak `VmRSS` **< 10 MB** while visible, **0 MB** after close, and trigger-to-first-frame **< 15 ms**.

### Manual Checklist (KDE Plasma 6 Wayland)
- Hold `Ctrl` and drag single/mixed files in Dolphin → donut opens centered at cursor with only valid formats.
- `Tab` / mouse wheel flips front ↔ back faces cleanly.
- Releasing outside the ring or in the center hub cancels without modifying source files.
- Plain drag without `Ctrl` keeps normal Dolphin move/copy behavior.
- Locking/unlocking the screen does not leave modifier/drag state stuck.
