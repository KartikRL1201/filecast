# FileCast Architecture

FileCast is a Linux-first, offline, drag-to-donut file converter written in Rust. Its primary engineering constraint is **< 10 MB idle RSS** while delivering instant radial menu latency and scaling toward full parity with [Filee](https://github.com/KnifeLemon/Filee)'s 343 format IDs.

**Current measured state (x86_64 Linux, KDE Plasma 6 Wayland):**
- `filecastd` idle RSS: **`3.82 MB`** (`3824 kB`, 2 threads)
- `filecast-donut` live Wayland RSS: **`7.10 MB`** (`7104 kB`, 1 thread, **0 MB** when closed)
- Cold donut render latency: **`6.98 ms`** (360×360 ARGB frame)
- Format coverage: **`272 / 343`** exact Filee IDs (**79.3%**, plus 5 extra IDs), **`33` engines** (**24 ready** on target machine), **`3,852` declared edges**
- Test suite: **`47 / 47` passing**, zero warnings

---

## 1. Core Design Principle

**Never link a GPU context, async runtime, codec suite, or heavy UI toolkit into the always-on daemon.**

Vulkan, OpenGL, EGL, `wgpu`, GTK, Qt, and Skia/C++ allocate **25–150 MB** of resident memory just sitting idle. Decoding large images, PDFs, or videos inside the daemon also permanently fragments its heap.

FileCast isolates responsibilities into separate, lean processes:

```mermaid
flowchart LR
    subgraph Idle["Always-On: filecastd (~3.8 MB RSS, 1.4 MB binary)"]
        D["filecastd\n(flock + poll + config)"]
        IPC["Unix socket (0600)\n$XDG_RUNTIME_DIR/filecast.sock"]
        Evdev["evdev drag listener\n(rustix::event::poll + XKB remap)"]
        Watch["Optional watch folders\n(0 threads if unconfigured)"]
        D --- IPC
        D --- Evdev
        D --- Watch
    end

    subgraph OnDemand["On-Demand (0 MB When Closed)"]
        Donut["filecast-donut (2.2 MB)\ntiny-skia + ab_glyph + xkbcommon\nwl_shm / x11rb (~7.1 MB peak)"]
        Worker["filecast worker (9.7 MB)\nshort-lived conversion process"]
    end

    Ext["Optional external engines\nffmpeg, magick, libreoffice, gs,\ntesseract, pandoc, calibre, rhwp,\nweasyprint, exiftool, 7z"]

    Evdev -- "Ctrl+drag" --> D
    CLI["filecast CLI / Dolphin menu"] --> IPC
    D -- "spawn --json" --> Donut
    Donut -- "selected preset JSON" --> D
    D -- "spawn worker (stdin JSON)" --> Worker
    Worker -- "optional exec" --> Ext
    D -- "notify-send + history.jsonl" --> User["Desktop / History"]
```

### Measured Memory & Binary Budget

| Binary | Role | Release Size | Linked Shared Libs (`ldd`) | RSS |
|---|---|---|---|---|
| `filecastd` | Always-on daemon | **1.4 MB** | `libc`, `libgcc_s` | **3.82 MB** idle |
| `filecast-donut` | On-demand radial overlay | **2.2 MB** | `libc`, `libm`, `libgcc_s`, `libxkbcommon` | **7.10 MB** open / **0 MB** closed |
| `filecast` | CLI & short-lived worker | **9.7 MB** | `libc`, `libm`, `libgcc_s` | Exits immediately after job |
| External engines | Optional heavy tools | — | System / `~/.local/share/filecast/engines/` | **0 MB** when idle |

> **Why `ab_glyph` instead of `fontdue`:** During benchmarking, `fontdue` eagerly compiled all ~6,000 glyph outlines of `DejaVuSans-Bold.ttf`, pushing `filecast-donut` to **24.3 MB RSS**. Switching to lazy `ab_glyph` cut live Wayland RSS nearly **4×** down to **6.06 MB** (and **7.10 MB** after adding `xkbcommon`).

---

## 2. Workspace Layout

```text
filecast/
├── Cargo.toml                         # workspace + thin-LTO stripped release profile
├── config/default.toml                # built-in presets, donut profiles, engine priority (embedded)
├── crates/
│   ├── filecast-core/                 # pure zero-OS library
│   │   ├── formats.rs                 # 280+ formats, compound extensions, magic-byte sniffing
│   │   ├── planner.rs                 # bounded Dijkstra RoutePlanner (MAX_STEPS = 3)
│   │   ├── presets.rs                 # Preset, OutputRule, ToolbarProfile, profile selector
│   │   ├── output.rs                  # OutputPathResolver, collision handling, rollback
│   │   ├── donut_math.rs              # pure arc math, hit-testing, flip curve
│   │   ├── config.rs                  # TOML loader, WatchRule, group sanitization
│   │   └── job.rs                     # Converter trait, JobRequest/JobResult JSON protocol
│   ├── filecast-engines/              # built-in Rust converters + external engine adapters
│   │   ├── image_rs.rs                # image crate (13 read / 11 write formats + transforms)
│   │   ├── svg.rs                     # resvg + tiny-skia (SVG/SVGZ -> PNG)
│   │   ├── archive.rs                 # zip, tar, tar.gz, tar.zst, gz, zst, cbz (zip-slip safe)
│   │   ├── containers.rs              # KRA, KMZ, LIVP, ZIP/TAR-backed packages
│   │   ├── data.rs                    # JSON, JSONL, YAML, TOML, CSV, XML
│   │   ├── records.rs                 # VCF, ICS, EML, HAR, FASTA/NEXUS/PHYLIP, Obsidian Canvas
│   │   ├── outlook.rs                 # OLE2/CFBF MSG -> EML + optional readpst PST -> ZIP
│   │   ├── geo.rs                     # GeoJSON, GPX, KML, SHP, GPKG (sqlite3), CSV
│   │   ├── model3d.rs                 # OBJ, STL (ASCII & binary), PLY, GLB, glTF, ASCII FBX
│   │   ├── cad_vector.rs              # SVG <-> DXF + optional dwg2dxf DWG -> DXF
│   │   ├── fonts.rs                   # TTF/OTF <-> WOFF/WOFF2 (pure-Rust Brotli)
│   │   ├── midi.rs                    # Standard MIDI -> MusicXML
│   │   ├── palettes.rs                # GPL, ACT, PAL -> JSON/TXT/SVG
│   │   ├── subtitles.rs               # SRT, VTT, ASS, SSA, LRC, TXT (BOM-safe)
│   │   ├── text.rs                    # Markdown / TXT -> HTML (pulldown-cmark)
│   │   ├── office_ooxml.rs            # OOXML XLSX/DOCX/PPTX & HTML tables
│   │   ├── pdf_lopdf.rs               # PDF merge & split (lopdf)
│   │   ├── pdf_tables.rs              # PDF -> XLSX/CSV (via poppler pdftotext -layout)
│   │   ├── external.rs                # ffmpeg, magick, 7z
│   │   ├── external_extra.rs          # libreoffice, poppler, ghostscript, tesseract, whisper, pandoc, calibre, rhwp, weasyprint, exiftool
│   │   ├── installer.rs               # pinned SHA-256 Linux x64 downloader (curl + sha256sum + tar)
│   │   └── runner.rs                  # EngineRegistry, managed-bin lookup, work dir (0700), executor
│   ├── filecast-platform/             # Linux OS layer
│   │   ├── paths.rs                   # XDG dirs + 0700 private dir helper
│   │   ├── ipc.rs                     # newline-delimited JSON over Unix socket
│   │   ├── trash.rs                   # pure-Rust freedesktop Trash + .trashinfo
│   │   └── history.rs                 # bounded 200-entry JSONL conversion history
│   ├── filecast-donut/                # standalone CPU-rendered radial menu
│   │   ├── app.rs                     # state machine, smart slice filtering, URI list parser
│   │   ├── renderer.rs                # tiny-skia + ab_glyph + RadialGradient shadow + sub-labels
│   │   ├── wayland.rs                 # wl_shm (memfd) + xdg_shell + wl_data_device + xkbcommon
│   │   └── x11.rs                     # x11rb override-redirect ARGB + XDND v5 + logical keysyms
│   ├── filecast-cli/                  # `filecast` CLI + hidden `worker` subcommand
│   └── filecastd/                     # tiny background daemon
│       ├── main.rs                    # flock, socket server, job spawning, notify-send, stale cleanup
│       ├── evdev_trigger.rs           # poll-based Ctrl+drag listener + XKB modifier remaps
│       └── watch.rs                   # optional settle-checked folder watcher
└── integrations/
    ├── kde/                           # KWin 6 script, Dolphin ServiceMenu (0755), install.sh
    └── systemd/filecastd.service      # user autostart unit
```

### Dependency Boundaries
- `filecast-core` has **zero** OS, display, or codec dependencies.
- `filecastd` depends **only** on `filecast-core` and `filecast-platform` — it never links `tiny-skia`, `image`, `resvg`, or `lopdf`.
- `filecast-donut` never links conversion codecs; it outputs selected preset metadata as JSON to stdout.

---

## 3. Core Engine & Routing (`filecast-core`, `filecast-engines`)

### 3.1 Format Detection
Two-stage detection in `formats.rs`:
1. Leading magic-byte sniffing (PNG, JPEG, WebP, GIF, BMP, TIFF, ICO, QOI, PDF, FLAC, OGG, MP3, MKV, MP4/AVIF/HEIC/M4A/MOV, 7Z, ZST, GZ, PSD, ZIP, TAR).
2. Extension refinement for wrapper containers (so `.docx`, `.pptx`, `.epub`, `.kra`, `.kmz`, `.livp`, `.tar.gz`, `.webm`, `.opus`, etc. retain their exact format ID).

### 3.2 Bounded Dijkstra `RoutePlanner`
- Converters declare weighted `ConversionEdge`s with optional flags (`DIRECT_ONLY`, `IMAGE_SOURCES_ONLY`, `FRAME_SEQUENCE`, `METADATA_ONLY`, `OCR`).
- Hard cap: **`MAX_STEPS = 3`**.
- Engine priority adds a small tie-breaker penalty (`0..=9`) so preferred engines win ties without forcing longer chains.
- Examples of unlocked automatic routes:
  - `pptx → pdf (libreoffice) → png (ghostscript)`
  - `svg → png (svg-resvg) → ico (image-rs)`
  - `gpl → svg (palettes-rs) → png (svg-resvg)`
  - `kmz → kml (containers-rs) → geojson (geo-rs)`
  - `canvas → svg (records-rs) → png (svg-resvg)`

### 3.3 Output Safety & External Engines
- `OutputPathResolver` supports templates (`{name}.{ext}`), `next_to_source` / `subfolder` / `fixed`, and `rename` / `skip` / `overwrite`.
- Never writes directly over the source file. On failure, `rollback()` deletes only paths uniquely created by that job.
- Intermediate multi-hop files live in `~/.cache/filecast/work/` (mode **`0700`**). Stale folders >24h old are pruned on daemon startup.
- LibreOffice runs with an isolated temporary `-env:UserInstallation=file://...` profile so headless conversions never collide with open GUI windows.
- `installer.rs` fetches optional Linux x86_64 engines (`7z`, `rhwp`, `pandoc`, `exiftool`, `calibre`) using system `curl`, `sha256sum`, and `tar` with pinned SHA-256 verification matching Filee's `engines.json`.

---

## 4. Donut Overlay & Input Handling (`filecast-donut`)

- **Rendering:** CPU-only `tiny-skia` into a single premultiplied ARGB buffer (`360×360×4` bytes ≈ **518 KB**), with a smooth `RadialGradient` shadow, translucent dark-glass sectors, indigo hover highlight, group markers, progress ring arc, and category sub-labels (`IMAGE`, `DOC`, `SLIDES`, `SHEET`, `EBOOK`, `VIDEO`, `AUDIO`, `SUBTITLE`, `GEO`, `3D`, `PALETTE`, `DATA`, `ARCHIVE`, `MERGE`, `SPLIT`, `UNPACK`).
- **Smart slice filtering:** automatically hides redundant same-format slices (e.g., no `PNG` slice when converting a `.png`) and hides `Merge PDF` for single-file selections.
- **Logical keyboard dispatch (never physical scancodes):**
  - **Wayland (`wayland.rs`):** binds `wl_seat` v7 and maps the compositor's keymap fd with **`MAP_PRIVATE`** via `xkbcommon::xkb::Keymap::new_from_fd` (required by `wl_keyboard` v7+), forwarding `Modifiers` so `caps:swapescape`, `caps:escape`, `Shift+Tab`, and alternate layouts all resolve cleanly to logical `Escape`, `Tab`/`ISO_Left_Tab`, and `Return`/`KP_Enter`.
  - **X11 (`x11.rs`):** resolves logical keysyms via `get_keyboard_mapping`.
  - **Dismissal:** closes immediately on logical `Esc`, right-click, center-hub click, clicking outside, losing `xdg_toplevel::State::Activated`, or losing keyboard focus (`wl_keyboard::Event::Leave` / X11 `FocusOut`) in click mode.
- **Drag-and-drop:** supports `wl_data_device` (`text/uri-list`) on Wayland and XDND v5 on X11.

---

## 5. Daemon, IPC & KDE Integration (`filecastd`, `integrations/`)

- **Single instance:** `flock(LOCK_EX | LOCK_NB)` on `$XDG_RUNTIME_DIR/filecast.lock`.
- **IPC socket:** newline-delimited JSON on `$XDG_RUNTIME_DIR/filecast.sock` (mode **`0600`**). Commands: `ping`, `status`, `show_donut`, `start_job`, `toggle_pause`, `set_paused`, `reload_config`, `shutdown`.
- **Global drag trigger (`evdev_trigger.rs`):** pure-Rust Linux `input_event` reader using `rustix::event::poll` (0.0% idle CPU, zero C `libinput` dependency). Reads `XKB_DEFAULT_OPTIONS` / KDE's `~/.config/kxkbrc` to remap swapped modifiers (`ctrl:swapcaps`, `ctrl:nocaps`, `caps:ctrl_modifier`, `ctrl:rctrl_ralt`, `altwin:swap_alt_win`, `altwin:swap_lalt_lwin`) logically.
- **Watch folders (`watch.rs`):** optional polling watcher spawned **only** when `[[watch]]` rules exist in `config.toml`; waits for size/mtime to settle before firing.
- **History (`history.rs`):** bounded 200-entry JSONL log at `~/.local/share/filecast/history.jsonl`.
- **KDE Plasma 6 integration:**
  - KWin 6 script centers `filecast-donut` on `workspace.cursorPos`, removes borders (`noBorder = true`), pins to active Activity & desktop, sets `keepAbove = true`, and assigns `workspace.activeWindow = w` so logical `Esc`/`Tab` and click-outside work immediately.
  - Dolphin ServiceMenu installed executable (`0755`) with absolute `Exec` path and `kbuildsycoca6 --noincremental` refresh.
  - `systemd --user` unit (`filecastd.service`) for automatic login startup.

---

## 6. Remaining Roadmap

1. **Remaining niche formats:** CAD Gerber/G-code, binary FBX/`3ds`/`mdl`, game/astronomy textures (`vtf`/`blp`/`fits`/`hgt`/`cals`/`ilbm`/`pdn`), embroidery (`dst`/`jef`/`pes`), diagram readers (`drawio`/`xmind`), AI upscale (`upscayl-bin`).
2. **Additional Linux desktop integrations:** GNOME Shell pointer extension (no `input` group), Hyprland window rules, X11 XInput2 global trigger.
3. **Pure D-Bus tray icon** (benchmarked to keep `filecastd` strictly < 10 MB RSS).
4. **Distribution packaging:** `.deb`, Arch `PKGBUILD`, release tarballs.
5. **Optional on-demand GUI settings app** editing the same `~/.config/filecast/config.toml` (**0 MB** when closed).
