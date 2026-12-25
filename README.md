# FileCast

**Drag. Drop. Converted — in 3.8 MB of RAM.**

FileCast is a fast, offline, Linux-first Rust file converter inspired by [Filee](https://github.com/KnifeLemon/Filee), featuring a radial **donut menu** that opens right at your cursor.

> **Status:** Working on Linux (tested live on **KDE Plasma 6 Wayland**). Currently covers **272 / 343** Filee format IDs (**79.3%**, plus 5 extra IDs), **33 engines** (**24 ready** out of the box on this machine), and **3,852 declared conversion edges** while using **3.82 MB** of idle RAM.

---

## Benchmarks (Measured on Linux x86_64)

| Metric | Measured | Notes |
|---|---|---|
| `filecastd` idle RAM | **3.82 MB RSS** | ~80× lighter than Filee's >300 MB idle; 2 threads |
| `filecast-donut` RAM (open on Wayland) | **7.10 MB RSS** | CPU-rendered via `tiny-skia` + `ab_glyph` (**0 MB** when closed) |
| Cold donut render latency | **6.98 ms** | 360×360 anti-aliased ARGB frame |
| Binary sizes (`--release`, stripped) | **1.4 MB** (`filecastd`) · **2.2 MB** (`filecast-donut`) · **9.7 MB** (`filecast`) | Zero GTK/Qt/EGL/Vulkan/Mesa links in daemon |
| Automated tests | **47 / 47 passing** | Zero warnings across all 6 workspace crates |

---

## Key Features

- **Radial donut menu at your cursor** — right-click in Dolphin (**Convert with FileCast**) or hold `Ctrl` + drag (via pure-Rust `evdev`). Redundant same-format slices (e.g., `PNG` for a `.png`) and single-file `Merge PDF` are automatically hidden, and each slice shows a clear category sub-label (`IMAGE`, `DOC`, `SLIDES`, `AUDIO`, `VIDEO`, `ARCHIVE`, `GEO`, `3D`, `PALETTE`, `SUBTITLE`, `DATA`).
- **Logical keyboard handling** — respects XKB remaps (like `caps:swapescape` / `caps:escape` and `ctrl:swapcaps`) on Wayland (`xkbcommon` via `MAP_PRIVATE`), X11 (`get_keyboard_mapping`), and `evdev`. `Tab` / scroll wheel flips front ↔ back faces; logical `Esc` or clicking outside dismisses cleanly.
- **Automatic multi-hop routing** — bounded Dijkstra planner (up to 3 hops) chains engines automatically (e.g., `pptx → pdf → png`, `svg → png → ico`, `gpl → svg → png`, `kmz → kml → geojson`, `canvas → svg → png`).
- **Safe outputs by default** — never overwrites the source directly; rolls back only job-created paths on failure; includes a pure-Rust freedesktop Trash helper.
- **Process-isolated workers** — conversions run in short-lived `filecast worker` processes so large images, PDFs, or videos never bloat `filecastd`.
- **Watch folders & history** — optional `[[watch]]` folders in `config.toml` (0 threads spawned when unused) and a bounded 200-entry history log (`filecast history`).
- **One-command optional engine installer** — `filecast install-engine <name>` downloads and SHA-256 verifies pinned Linux x64 binaries (`7z`, `rhwp`, `pandoc`, `exiftool`, `calibre`) into `~/.local/share/filecast/engines/`.
- **Offline & private** — no uploads, no telemetry.

---

## Install (Linux)

```sh
git clone https://github.com/KartikRL1201/filecast.git
cd filecast
./integrations/install.sh
```

No root required. `./integrations/install.sh`:
1. Installs local `target/dist/*` or `target/release/*` binaries if present.
2. Otherwise downloads the prebuilt **~6 MB** stripped `filecast-linux-x86_64.tar.gz` from GitHub Releases (verified via `SHA256SUMS`, **zero compile time**).
3. Falls back to building from source (`./integrations/install.sh --from-source`), automatically enabling `clang`+`lld` and system `libzstd` when available.

For developers building from source:
- `cargo build --release` uses parallel `codegen-units = 16`, `opt-level = 2`, and `lto = false` for faster local builds & near-instant incremental links.
- `cargo build --profile dist` uses `opt-level = 3`, `lto = "thin"`, and `codegen-units = 1` (used by `.github/workflows/release.yml` for GitHub Releases).
- Optional fast linker config: copy `.cargo/config.toml.example` to `.cargo/config.toml`.

It auto-detects your installed file managers (pass `--all` to install every menu) and installs:
- Binaries to `~/.local/bin/{filecast,filecast-donut,filecastd}`
- **File manager integrations:**
  - **Dolphin (KDE)** — ServiceMenu (`0755`) + KWin 6 script (borderless, centered on cursor, active Activity/desktop)
  - **Nautilus (GNOME Files)** — *Scripts → Convert with FileCast*
  - **Thunar (XFCE)** — Custom Action (*Convert with FileCast*)
  - **Nemo (Cinnamon)** — Action (*Convert with FileCast*)
  - **Caja (MATE)** — *Scripts → Convert with FileCast*
  - **PCManFM / PCManFM-Qt (LXDE/LXQt)** — Action (*Convert with FileCast*)
  - **Yazi** — plugin (`filecast.yazi`; bind `run = "plugin filecast"`)
- systemd user service (`filecastd.service`, enabled under `graphical-session.target` so it starts automatically after login with `WAYLAND_DISPLAY`/`DISPLAY` ready)

To uninstall cleanly:

```sh
./integrations/install.sh --uninstall
```

*(Note: global `Ctrl` + drag — hold `Ctrl`, click a file, and drag slightly to pop the donut at your cursor — uses `evdev` and requires membership in the `input` group; right-click menus and CLI work everywhere without it.)*

---

## CLI Usage

```sh
filecast convert photo.png --to webp --quality 84
filecast convert icon.svg --to ico
filecast convert deck.pptx --to pdf
filecast convert a.pdf b.pdf --to pdf --combine
filecast convert file1.txt file2.png --to tar.gz --combine
filecast routes pptx png
filecast targets svg
filecast engines
filecast formats
filecast history
filecast show file1.png file2.pdf
filecast status | pause | reload | quit
filecast config --init
filecast install-engine 7z
```

---

## Format Coverage (272 / 343 vs Filee)

| Engine | Type | Highlights |
|---|---|---|
| `image-rs` | Built-in Rust | PNG, JPG, WebP, GIF, BMP, TIFF, ICO, QOI, TGA, PPM, DDS, HDR, Farbfeld |
| `svg-resvg` | Built-in Rust | SVG / SVGZ rasterization (chains to any image format) |
| `archive-rs` | Built-in Rust | ZIP, TAR, TAR.GZ, TAR.ZST, GZ, ZST, CBZ (zip-slip safe) |
| `containers-rs` | Built-in Rust | Krita `.kra`, Google Earth `.kmz`, Live Photo `.livp`, `.zxp`, `.aab`, `.msix`, Minecraft packs, `.cbt`, `.tgz`/`.tbz2`/`.txz`/`.tzst` |
| `data-rs` | Built-in Rust | JSON, JSONL, YAML, TOML, CSV, XML |
| `records-rs` | Built-in Rust | vCard (`.vcf`), iCalendar (`.ics`), Email (`.eml`), `.har`, FASTA/NEXUS/PHYLIP, Obsidian `.canvas` (→ MD/SVG/PNG) |
| `outlook-msg` | Built-in Rust | Outlook `.msg` OLE2/CFBF parser (MSG → EML; auto-chains to TXT/HTML/JSON) |
| `geo-rs` | Built-in Rust | GeoJSON, GPX, KML, ESRI `.shp`, GeoPackage `.gpkg` (via `sqlite3`), CSV |
| `model3d-rs` | Built-in Rust | OBJ, STL (ASCII & binary), PLY, GLB, glTF, ASCII FBX 7.x |
| `cad-rs` | Built-in Rust | SVG ↔ DXF (auto-chains DXF → SVG → PNG/JPG/PDF) |
| `font-rs` | Built-in Rust | TTF / OTF ↔ WOFF / WOFF2 (pure-Rust Brotli) |
| `midi-rs` | Built-in Rust | Standard MIDI (`.mid`) → MusicXML sheet music |
| `palettes-rs` | Built-in Rust | GIMP `.gpl`, Adobe `.act`, JASC `.pal` → JSON/TXT/SVG/PNG |
| `subtitles-rs` | Built-in Rust | SRT, WebVTT, ASS, SSA, LRC, TXT |
| `text-rs` | Built-in Rust | Markdown / TXT → HTML |
| `office-rs` | Built-in Rust | OOXML: XLSX↔CSV↔TSV↔JSON, DOCX→MD/TXT/HTML/tables, HTML tables, PPTX→MD/TXT |
| `pdf-lopdf` | Built-in Rust | PDF merge & split |
| `pdf-tables` | External (`poppler`) | PDF table extraction → XLSX / CSV |
| `poppler` | External | Multi-page PDF → TXT / HTML / SVG |
| `ffmpeg` | External | 28 video & 35 audio formats, GIF, audio extraction |
| `magick` | External | HEIC, AVIF, JXL, JP2, PSD/PSB, XCF, RAW, EXR, DICOM, PCX, XPM, XBM, etc. |
| `libreoffice` | External | Direct `pdf → docx/odt/rtf/html/pptx/odp`, Office/ODF/Pages/Numbers/Keynote, CDR/VSD/CGM/EMF/WMF |
| `ghostscript` | External | PDF optimize/compress, PDF ↔ EPS/PS, PDF → PNG/JPG/TIFF |
| `tesseract` | External | OCR images → TXT / searchable PDF |
| `dwg2dxf` | External (optional) | LibreDWG DWG → DXF (auto-chains to SVG/PNG/PDF) |
| `readpst` | External (optional) | libpst PST → ZIP of EML messages |
| `whisper` | External (optional) | `whisper.cpp` speech-to-subtitle transcription |
| `pandoc` | External (installable) | RST, LaTeX, Org, AsciiDoc, Typst, MediaWiki, DocBook, Jupyter, Textile, man, OPML |
| `calibre` | External (installable) | EPUB, MOBI, AZW3/AZW/AZW4, FB2, LIT, LRF, CHM, PDB, PML, RB, SNB, TCR, HTMLZ, TXTZ |
| `rhwp` | External (installable) | HWP ↔ HWPX, PDF, MD, HTML, TXT |
| `weasyprint` | External | HTML/CSS → PDF |
| `exiftool` | External (installable) | Strip/clean metadata |
| `7z` | External (installable) | 7Z, RAR, ISO, CAB, DMG, MSI, CPIO, DEB, RPM, LZMA, LHA, ARJ, CBR, CB7 |

---

## Configuration

Settings live in `~/.config/filecast/config.toml` (generate it with `filecast config --init`, reload live with `filecast reload`). Embedded defaults from [config/default.toml](config/default.toml) are used when no user file exists.

---

## Monitoring Resource Usage

```sh
ps -eo pid,rss,vsz,pcpu,comm | grep -E 'PID|filecast'
grep -E '^(Name|VmRSS|VmHWM|Threads):' /proc/$(pidof filecastd)/status
systemctl --user status filecastd
filecast status
```

*(In KDE System Monitor, check the **Processes** tab and search `filecastd`.)*

---

## Documentation & Roadmap

- [ARCHITECTURE.md](ARCHITECTURE.md) — system design, memory budget, multi-process layout, routing engine, Wayland/X11/XKB architecture, and remaining roadmap.
- **Next milestones:** native desktop settings app (`0 MB` idle when closed), remaining niche formats (Gerber/G-code, binary FBX/`3ds`/`mdl`, `vtf`/`blp`, `fits`, `drawio`/`xmind`), GNOME Shell extension & Hyprland window rules, and distro packaging (`.deb` / Arch `PKGBUILD`).

---

## Inspiration & License

Inspired by [Filee](https://github.com/KnifeLemon/Filee) by Myeonggu Kim (KnifeLemon) and contributors. Licensed under MIT.
